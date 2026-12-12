//! Cloud folder sync for meeting memory (C9).
//!
//! The desktop app keeps its meeting documents local ([`crate::meetings`]) and
//! mirrors folder *metadata* to fox-api: create, rename, save-as-folder, delete
//! and the per-folder memory switch. Every operation goes through an in-memory
//! plus on-disk queue, so the UI never waits on the network and a failed or
//! offline request is retried with backoff. Operations are keyed per folder (or
//! per meeting) and deduplicated, which makes enqueueing the same change twice
//! harmless.
//!
//! Starting a folder meeting tries one short, synchronous create first (the
//! caller passes a timeout); when that fails the meeting starts without a
//! `folder_id` and the queue reconciles the folder later.
//!
//! The HTTP client lives behind [`CloudApi`] so the queue and its backoff are
//! unit tested with a fake, and the real implementation reuses
//! [`foxai_core::auth::AuthManager`]'s access-token handling (including refresh
//! and the single `401` retry).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use foxai_core::api::{CloudFolder, CloudMeeting};
use foxai_core::auth::{AuthError, AuthManager};
use serde::{Deserialize, Serialize};

use crate::mapping::MeetingMode;
use crate::meetings::{Answer, Meeting, MeetingStore, TranscriptTurn, is_uuid, now_millis};

/// File name of the durable pending queue under the data directory.
const QUEUE_FILE: &str = "cloud-queue.json";
/// Longest backoff between two attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(300);
/// A server-only meeting ends up in the app only this many milliseconds after
/// it ended, so a meeting the server has not stored yet is never deleted.
const DELETED_MEETING_GRACE_MS: u64 = 10 * 60 * 1_000;
/// Most meetings one pull imports, so a large account fills in over a few
/// ticks instead of blocking the sync thread.
pub const MAX_IMPORTS_PER_PULL: usize = 20;

/// Why a cloud call failed.
///
/// [`Self::NotFound`] is kept apart from every other failure because the queue
/// treats "already gone" differently from "try again later": a deleted meeting
/// must not be retried forever.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudError {
    /// fox-api answered `404`: the object does not exist (any more).
    NotFound(String),
    /// Any other failure (offline, `500`, a rejected token, …).
    Other(String),
}

impl CloudError {
    /// Wrap a local/store failure that is not about a missing object.
    fn other(message: impl Into<String>) -> Self {
        Self::Other(message.into())
    }
}

impl std::fmt::Display for CloudError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(message) | Self::Other(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for CloudError {}

impl From<String> for CloudError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

/// The result of one cloud call.
pub type CloudResult<T> = Result<T, CloudError>;

/// The cloud API the sync queue talks to.
///
/// It is synchronous on purpose: the queue runs on its own background thread
/// and tests inject a fake without a runtime. [`AuthCloudApi`] bridges to the
/// async fox-api client.
pub trait CloudApi: Send + Sync {
    /// Create a named cloud folder.
    fn create_folder(&self, name: &str) -> CloudResult<CloudFolder>;
    /// Rename a cloud folder, optionally changing its memory mode.
    fn rename_folder(&self, id: &str, name: &str, memory: Option<bool>)
    -> CloudResult<CloudFolder>;
    /// Delete a cloud folder; the server keeps its meetings.
    fn delete_folder(&self, id: &str) -> CloudResult<()>;
    /// Name an existing auto folder (save-as-folder).
    fn save_folder_as_folder(&self, id: &str, name: &str) -> CloudResult<CloudFolder>;
    /// The cloud folder a meeting currently belongs to.
    fn meeting_folder(&self, meeting_id: &str) -> CloudResult<String>;
    /// Every cloud folder, including hidden auto folders.
    fn folders(&self) -> CloudResult<Vec<CloudFolder>>;
    /// Every cloud meeting, newest first.
    fn meetings(&self) -> CloudResult<Vec<CloudMeeting>>;
    /// One meeting with its transcript and answers.
    fn meeting(&self, meeting_id: &str) -> CloudResult<CloudMeeting>;
    /// Move a meeting into another cloud folder.
    fn move_meeting(&self, meeting_id: &str, folder_id: &str) -> CloudResult<CloudMeeting>;
    /// Delete a meeting. `404` is reported as [`CloudError::NotFound`].
    fn delete_meeting(&self, meeting_id: &str) -> CloudResult<()>;
    /// Rename a meeting.
    fn rename_meeting(&self, meeting_id: &str, title: &str) -> CloudResult<CloudMeeting>;
}

/// The production [`CloudApi`]: fox-api through the shared auth manager.
pub struct AuthCloudApi {
    auth: Arc<AuthManager>,
}

impl AuthCloudApi {
    /// Wrap the signed-in user's auth manager.
    pub fn new(auth: Arc<AuthManager>) -> Self {
        Self { auth }
    }

    fn run<T>(
        &self,
        future: impl std::future::Future<Output = Result<T, AuthError>>,
    ) -> CloudResult<T> {
        match tauri::async_runtime::block_on(future) {
            Ok(value) => Ok(value),
            Err(AuthError::Api(error)) if error.is_not_found() => {
                Err(CloudError::NotFound(error.to_string()))
            }
            Err(error) => Err(CloudError::Other(error.to_string())),
        }
    }
}

impl CloudApi for AuthCloudApi {
    fn create_folder(&self, name: &str) -> CloudResult<CloudFolder> {
        self.run(self.auth.create_cloud_folder(name))
    }

    fn rename_folder(
        &self,
        id: &str,
        name: &str,
        memory: Option<bool>,
    ) -> CloudResult<CloudFolder> {
        let mode = memory.map(|memory| if memory { "on" } else { "off" });
        self.run(self.auth.rename_cloud_folder(id, name, mode))
    }

    fn delete_folder(&self, id: &str) -> CloudResult<()> {
        self.run(self.auth.delete_cloud_folder(id))
    }

    fn save_folder_as_folder(&self, id: &str, name: &str) -> CloudResult<CloudFolder> {
        self.run(self.auth.save_cloud_folder_as_folder(id, name))
    }

    fn meeting_folder(&self, meeting_id: &str) -> CloudResult<String> {
        let meeting = self.run(self.auth.cloud_meeting(meeting_id))?;
        if meeting.folder_id.trim().is_empty() {
            return Err(CloudError::other("the meeting has no folder yet"));
        }
        Ok(meeting.folder_id)
    }

    fn folders(&self) -> CloudResult<Vec<CloudFolder>> {
        self.run(self.auth.cloud_folders())
    }

    fn meetings(&self) -> CloudResult<Vec<CloudMeeting>> {
        self.run(self.auth.cloud_meetings())
    }

    fn meeting(&self, meeting_id: &str) -> CloudResult<CloudMeeting> {
        self.run(self.auth.cloud_meeting(meeting_id))
    }

    fn move_meeting(&self, meeting_id: &str, folder_id: &str) -> CloudResult<CloudMeeting> {
        self.run(self.auth.move_cloud_meeting(meeting_id, folder_id))
    }

    fn delete_meeting(&self, meeting_id: &str) -> CloudResult<()> {
        self.run(self.auth.delete_cloud_meeting(meeting_id))
    }

    fn rename_meeting(&self, meeting_id: &str, title: &str) -> CloudResult<CloudMeeting> {
        self.run(self.auth.rename_cloud_meeting(meeting_id, title))
    }
}

/// One folder/meeting change waiting for fox-api.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CloudOp {
    /// Create the cloud folder for a local folder.
    CreateFolder {
        /// Local folder id.
        local_id: String,
        /// Folder name.
        name: String,
    },
    /// Rename a folder (also carries the current memory switch).
    RenameFolder {
        /// Local folder id.
        local_id: String,
        /// New name.
        name: String,
    },
    /// Change the cloud folder's `memory_mode`.
    SetMemory {
        /// Local folder id.
        local_id: String,
        /// Memory on/off.
        memory: bool,
    },
    /// Delete the cloud folder.
    DeleteFolder {
        /// Local folder id.
        local_id: String,
        /// Cloud id captured at delete time, when it was known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cloud_id: Option<String>,
    },
    /// Save an existing cloud folder as a named folder.
    SaveFolderAsFolder {
        /// Local folder id.
        local_id: String,
        /// Cloud id captured at save time, when it was known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cloud_id: Option<String>,
        /// New name.
        name: String,
    },
    /// Name the auto folder a streamed meeting created, so its history stays
    /// together.
    SaveMeetingAsFolder {
        /// Cloud meeting UUID.
        meeting_id: String,
        /// Local folder id to write the resolved cloud folder id back to.
        local_id: String,
        /// New name.
        name: String,
    },
    /// Delete a cloud meeting the user deleted in the app.
    DeleteMeeting {
        /// Cloud meeting UUID.
        meeting_id: String,
    },
    /// Rename a cloud meeting.
    RenameMeeting {
        /// Cloud meeting UUID.
        meeting_id: String,
        /// New title.
        title: String,
    },
    /// Move a cloud meeting into the local folder's cloud folder.
    MoveMeeting {
        /// Cloud meeting UUID.
        meeting_id: String,
        /// Local folder id; its cloud id is resolved when the op runs.
        local_folder_id: String,
    },
}

impl CloudOp {
    /// The deduplication key: one pending change per folder or per kind of
    /// meeting change.
    pub fn key(&self) -> String {
        match self {
            Self::SaveMeetingAsFolder { meeting_id, .. } => format!("meeting:{meeting_id}"),
            Self::DeleteMeeting { meeting_id } => format!("meeting-delete:{meeting_id}"),
            Self::RenameMeeting { meeting_id, .. } => format!("meeting-title:{meeting_id}"),
            Self::MoveMeeting { meeting_id, .. } => format!("meeting-folder:{meeting_id}"),
            Self::CreateFolder { local_id, .. }
            | Self::RenameFolder { local_id, .. }
            | Self::SetMemory { local_id, .. }
            | Self::DeleteFolder { local_id, .. }
            | Self::SaveFolderAsFolder { local_id, .. } => format!("folder:{local_id}"),
        }
    }

    /// True for a change that a delete of `meeting_id` supersedes.
    fn is_meeting_edit_of(&self, meeting_id: &str) -> bool {
        match self {
            Self::DeleteMeeting { meeting_id: id }
            | Self::RenameMeeting { meeting_id: id, .. }
            | Self::MoveMeeting { meeting_id: id, .. }
            | Self::SaveMeetingAsFolder { meeting_id: id, .. } => id == meeting_id,
            _ => false,
        }
    }

    /// True for a change of one local folder's metadata.
    fn is_folder_edit_of(&self, local_id: &str) -> bool {
        match self {
            Self::CreateFolder { local_id: id, .. }
            | Self::RenameFolder { local_id: id, .. }
            | Self::SetMemory { local_id: id, .. }
            | Self::DeleteFolder { local_id: id, .. }
            | Self::SaveFolderAsFolder { local_id: id, .. } => id == local_id,
            _ => false,
        }
    }
}

/// A queued operation and its retry state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingOp {
    /// The change to apply.
    pub op: CloudOp,
    /// Failed attempts so far.
    #[serde(default)]
    pub attempts: u32,
    /// Earliest Unix millisecond time of the next attempt.
    #[serde(default)]
    pub next_at: u64,
}

/// The pending operations, persisted as JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudQueue {
    /// Operations, oldest enqueue first.
    #[serde(default)]
    pub ops: Vec<PendingOp>,
}

/// Backoff after `attempts` failed attempts: 1 s, 2 s, 4 s, … capped at 5 min.
pub fn backoff(attempts: u32) -> Duration {
    let exponent = attempts.saturating_sub(1).min(9);
    let seconds = 1u64.checked_shl(exponent).unwrap_or(MAX_BACKOFF.as_secs());
    Duration::from_secs(seconds.min(MAX_BACKOFF.as_secs()).max(1))
}

impl CloudQueue {
    /// Load the queue from `path`; a missing or unreadable file is empty.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Persist the queue atomically enough for a recovery file.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, bytes).map_err(|error| error.to_string())?;
        fs::rename(&tmp, path).map_err(|error| error.to_string())
    }

    /// Add or replace the operation for the same key.
    ///
    /// A delete of a meeting also drops every other pending change for it: the
    /// meeting is gone, so a rename, a move or "save as folder" could only fail
    /// (and retry) forever.
    pub fn enqueue(&mut self, op: CloudOp, now: u64) {
        if let CloudOp::DeleteMeeting { meeting_id } = &op {
            self.ops
                .retain(|entry| !entry.op.is_meeting_edit_of(meeting_id));
        }
        let key = op.key();
        if let Some(entry) = self.ops.iter_mut().find(|entry| entry.op.key() == key) {
            entry.op = op;
            entry.attempts = 0;
            entry.next_at = now;
        } else {
            self.ops.push(PendingOp {
                op,
                attempts: 0,
                next_at: now,
            });
        }
    }

    /// True when a change for this cloud meeting is still pending; the pull
    /// must leave the meeting alone so the local edit wins.
    pub fn blocks_meeting(&self, meeting_id: &str) -> bool {
        self.ops
            .iter()
            .any(|entry| entry.op.is_meeting_edit_of(meeting_id))
    }

    /// True when a change for this local folder is still pending.
    pub fn blocks_folder(&self, local_id: &str) -> bool {
        self.ops
            .iter()
            .any(|entry| entry.op.is_folder_edit_of(local_id))
    }

    /// True when a pending change already targets this cloud folder, so the
    /// pull must not re-create or re-delete it locally.
    pub fn blocks_cloud_folder(&self, cloud_id: &str) -> bool {
        self.ops.iter().any(|entry| match &entry.op {
            CloudOp::DeleteFolder {
                cloud_id: Some(id), ..
            }
            | CloudOp::SaveFolderAsFolder {
                cloud_id: Some(id), ..
            } => id == cloud_id,
            _ => false,
        })
    }

    /// The first operation whose retry time has come.
    pub fn due(&self, now: u64) -> Option<&CloudOp> {
        self.ops
            .iter()
            .find(|entry| entry.next_at <= now)
            .map(|entry| &entry.op)
    }

    /// Forget a completed operation.
    pub fn remove(&mut self, op: &CloudOp) {
        let key = op.key();
        self.ops.retain(|entry| entry.op.key() != key);
    }

    /// Record a failure and schedule the next attempt; returns the delay.
    pub fn fail(&mut self, op: &CloudOp, now: u64) -> Duration {
        let key = op.key();
        let Some(entry) = self.ops.iter_mut().find(|entry| entry.op.key() == key) else {
            return backoff(1);
        };
        entry.attempts = entry.attempts.saturating_add(1);
        let delay = backoff(entry.attempts);
        entry.next_at = now.saturating_add(delay.as_millis() as u64);
        delay
    }

    /// Number of pending operations.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// True when nothing is pending.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// The queue plus the API and the local store it reconciles with.
pub struct CloudClient {
    api: Arc<dyn CloudApi>,
    store: MeetingStore,
    queue_path: PathBuf,
    queue: Mutex<CloudQueue>,
}

impl CloudClient {
    /// Build a client, loading any queue left by an earlier run.
    pub fn new(api: Arc<dyn CloudApi>, store: MeetingStore, queue_path: PathBuf) -> Self {
        let queue = CloudQueue::load(&queue_path);
        Self {
            api,
            store,
            queue_path,
            queue: Mutex::new(queue),
        }
    }

    /// The production queue file under the data directory.
    pub fn default_queue_path() -> PathBuf {
        foxai_core::paths::data_dir()
            .map(|dir| dir.join(QUEUE_FILE))
            .unwrap_or_else(|_| PathBuf::from(QUEUE_FILE))
    }

    /// Queue one change; failures to persist are logged, never fatal.
    pub fn enqueue(&self, op: CloudOp) {
        let mut queue = self
            .queue
            .lock()
            .expect("cloud queue mutex is not poisoned");
        queue.enqueue(op, now_millis());
        if let Err(error) = queue.save(&self.queue_path) {
            tracing::warn!(error, "could not persist the cloud queue");
        }
    }

    /// Create a folder right now (used by the bounded pre-start attempt).
    pub fn create_now(&self, name: &str) -> CloudResult<CloudFolder> {
        self.api.create_folder(name)
    }

    /// List the user's cloud folders, including hidden auto folders.
    pub fn list_folders(&self) -> CloudResult<Vec<CloudFolder>> {
        self.api.folders()
    }

    /// Queue a create for a local folder.
    pub fn enqueue_create(&self, local_id: &str, name: &str) {
        self.enqueue(CloudOp::CreateFolder {
            local_id: local_id.to_owned(),
            name: name.to_owned(),
        });
    }

    /// Queue a rename (and the current memory switch) for a local folder.
    pub fn enqueue_rename(&self, local_id: &str, name: &str) {
        self.enqueue(CloudOp::RenameFolder {
            local_id: local_id.to_owned(),
            name: name.to_owned(),
        });
    }

    /// Queue a memory-mode change for a local folder.
    pub fn enqueue_memory(&self, local_id: &str, memory: bool) {
        self.enqueue(CloudOp::SetMemory {
            local_id: local_id.to_owned(),
            memory,
        });
    }

    /// Queue a delete, carrying the cloud id when it is already known.
    pub fn enqueue_delete(&self, local_id: &str, cloud_id: Option<&str>) {
        self.enqueue(CloudOp::DeleteFolder {
            local_id: local_id.to_owned(),
            cloud_id: cloud_id.map(str::to_owned),
        });
    }

    /// Queue "save as folder" for an existing cloud folder, or for the auto
    /// folder a streamed meeting created.
    pub fn enqueue_save_as_folder(
        &self,
        local_id: &str,
        cloud_id: Option<&str>,
        meeting_id: Option<&str>,
        name: &str,
    ) {
        match (meeting_id.filter(|id| is_uuid(id)), cloud_id) {
            (Some(meeting_id), _) => self.enqueue(CloudOp::SaveMeetingAsFolder {
                meeting_id: meeting_id.to_owned(),
                local_id: local_id.to_owned(),
                name: name.to_owned(),
            }),
            (None, Some(cloud_id)) => self.enqueue(CloudOp::SaveFolderAsFolder {
                local_id: local_id.to_owned(),
                cloud_id: Some(cloud_id.to_owned()),
                name: name.to_owned(),
            }),
            (None, None) => self.enqueue_create(local_id, name),
        }
    }

    /// Pending operation count (tests and diagnostics).
    pub fn pending(&self) -> usize {
        self.queue
            .lock()
            .expect("cloud queue mutex is not poisoned")
            .len()
    }

    /// Queue the deletion of a meeting that streamed to the cloud.
    ///
    /// This also drops a pending rename or move for the same meeting ([`CloudQueue::enqueue`]).
    pub fn enqueue_delete_meeting(&self, meeting_id: &str) {
        self.enqueue(CloudOp::DeleteMeeting {
            meeting_id: meeting_id.to_owned(),
        });
    }

    /// Queue a title change for a meeting that streamed to the cloud.
    pub fn enqueue_rename_meeting(&self, meeting_id: &str, title: &str) {
        self.enqueue(CloudOp::RenameMeeting {
            meeting_id: meeting_id.to_owned(),
            title: title.to_owned(),
        });
    }

    /// Queue a move of a meeting into a local folder. The folder's cloud id is
    /// resolved when the op runs; until the folder exists on the server the op
    /// fails and retries with the queue's backoff.
    pub fn enqueue_move_meeting(&self, meeting_id: &str, local_folder_id: &str) {
        self.enqueue(CloudOp::MoveMeeting {
            meeting_id: meeting_id.to_owned(),
            local_folder_id: local_folder_id.to_owned(),
        });
    }

    /// Run every operation whose retry time has come. `now` is injectable so
    /// backoff is deterministic in tests.
    pub fn flush(&self, now: u64) {
        loop {
            let next = {
                let queue = self
                    .queue
                    .lock()
                    .expect("cloud queue mutex is not poisoned");
                queue.due(now).cloned()
            };
            let Some(op) = next else {
                break;
            };
            match run(&*self.api, &self.store, &op) {
                Ok(()) => {
                    let mut queue = self
                        .queue
                        .lock()
                        .expect("cloud queue mutex is not poisoned");
                    queue.remove(&op);
                    if let Err(error) = queue.save(&self.queue_path) {
                        tracing::warn!(error, "could not persist the cloud queue");
                    }
                }
                Err(error) => {
                    tracing::warn!(error = %error, op = ?op.key(), "cloud sync failed; will retry");
                    let mut queue = self
                        .queue
                        .lock()
                        .expect("cloud queue mutex is not poisoned");
                    let delay = queue.fail(&op, now);
                    if let Err(error) = queue.save(&self.queue_path) {
                        tracing::warn!(error, "could not persist the cloud queue");
                    }
                    tracing::debug!(
                        retry_in_secs = delay.as_secs(),
                        "cloud sync retry scheduled"
                    );
                    break;
                }
            }
        }
    }
}

/// Apply one operation, writing resolved cloud ids back to the local store.
fn run(api: &dyn CloudApi, store: &MeetingStore, op: &CloudOp) -> CloudResult<()> {
    match op {
        CloudOp::CreateFolder { local_id, name } => {
            let Some(folder) = store.folder(local_id).map_err(|error| error.to_string())? else {
                return Ok(());
            };
            // A pre-start attempt may have created the folder just before this
            // queued create ran; renaming it is the safe, non-duplicating path.
            if let Some(cloud_id) = folder.cloud_id.as_deref() {
                api.rename_folder(cloud_id, name, Some(folder.memory))?;
                return Ok(());
            }
            let cloud = api.create_folder(name)?;
            store
                .set_folder_cloud_id(local_id, &cloud.id)
                .map_err(|error| error.to_string())?;
            if !folder.memory {
                api.rename_folder(&cloud.id, name, Some(false))?;
            }
            Ok(())
        }
        CloudOp::RenameFolder { local_id, name } => {
            let Some(folder) = store.folder(local_id).map_err(|error| error.to_string())? else {
                return Ok(());
            };
            match folder.cloud_id.as_deref() {
                Some(cloud_id) => {
                    let cloud = api.rename_folder(cloud_id, name, Some(folder.memory))?;
                    store
                        .set_folder_cloud_id(local_id, &cloud.id)
                        .map_err(|error| error.to_string())?;
                }
                None => {
                    let cloud = api.create_folder(name)?;
                    store
                        .set_folder_cloud_id(local_id, &cloud.id)
                        .map_err(|error| error.to_string())?;
                    api.rename_folder(&cloud.id, name, Some(folder.memory))?;
                }
            }
            Ok(())
        }
        CloudOp::SetMemory { local_id, memory } => {
            let Some(folder) = store.folder(local_id).map_err(|error| error.to_string())? else {
                return Ok(());
            };
            match folder.cloud_id.as_deref() {
                Some(cloud_id) => {
                    api.rename_folder(cloud_id, &folder.name, Some(*memory))?;
                }
                None => {
                    let cloud = api.create_folder(&folder.name)?;
                    store
                        .set_folder_cloud_id(local_id, &cloud.id)
                        .map_err(|error| error.to_string())?;
                    api.rename_folder(&cloud.id, &folder.name, Some(*memory))?;
                }
            }
            Ok(())
        }
        CloudOp::DeleteFolder { local_id, cloud_id } => {
            let stored = store
                .folder(local_id)
                .map_err(|error| error.to_string())?
                .and_then(|folder| folder.cloud_id);
            let Some(cloud_id) = cloud_id.clone().or(stored) else {
                return Ok(());
            };
            api.delete_folder(&cloud_id)
        }
        CloudOp::SaveFolderAsFolder {
            local_id,
            cloud_id,
            name,
        } => {
            let stored = store
                .folder(local_id)
                .map_err(|error| error.to_string())?
                .and_then(|folder| folder.cloud_id);
            let Some(cloud_id) = cloud_id.clone().or(stored) else {
                return Ok(());
            };
            let cloud = api.save_folder_as_folder(&cloud_id, name)?;
            store
                .set_folder_cloud_id(local_id, &cloud.id)
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        CloudOp::SaveMeetingAsFolder {
            meeting_id,
            local_id,
            name,
        } => {
            let folder_id = api.meeting_folder(meeting_id)?;
            api.save_folder_as_folder(&folder_id, name)?;
            store
                .set_folder_cloud_id(local_id, &folder_id)
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        CloudOp::DeleteMeeting { meeting_id } => match api.delete_meeting(meeting_id) {
            // The meeting may already be gone (deleted on the website, or a
            // retry of a request that did go through): that is success.
            Ok(()) | Err(CloudError::NotFound(_)) => Ok(()),
            Err(error) => Err(error),
        },
        CloudOp::RenameMeeting { meeting_id, title } => {
            api.rename_meeting(meeting_id, title)?;
            Ok(())
        }
        CloudOp::MoveMeeting {
            meeting_id,
            local_folder_id,
        } => {
            let Some(folder) = store
                .folder(local_folder_id)
                .map_err(|error| error.to_string())?
            else {
                // The folder was deleted locally after the move; its own queued
                // delete already moved the meetings server-side.
                return Ok(());
            };
            let Some(cloud_id) = folder.cloud_id.as_deref() else {
                // The folder is still being created; retry with the queue's
                // backoff instead of dropping the move.
                return Err(CloudError::other(format!(
                    "the local folder `{local_folder_id}` has no cloud id yet"
                )));
            };
            api.move_meeting(meeting_id, cloud_id)?;
            Ok(())
        }
    }
}

/// What one pull changed, so the caller refreshes the UI only when needed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PullOutcome {
    /// True when a local folder or meeting changed.
    pub changed: bool,
    /// Meetings imported from fox-api in this pass.
    pub imported: usize,
}

impl CloudClient {
    /// Reconcile the local store with fox-api (server → app).
    ///
    /// Both lists are read before anything is touched: a failing call aborts
    /// the pull, so no decision is ever taken on a partial server view. A local
    /// change still waiting in the queue always wins over the server copy, and
    /// `active_meeting` (the one being recorded) is never changed or deleted
    /// here — the session owns that document.
    ///
    /// `now` is injectable so the delete grace period is deterministic in
    /// tests.
    pub fn pull(&self, active_meeting: Option<&str>, now: u64) -> CloudResult<PullOutcome> {
        let cloud_folders = self.api.folders()?;
        let cloud_meetings = self.api.meetings()?;
        let pending = self
            .queue
            .lock()
            .expect("cloud queue mutex is not poisoned")
            .clone();
        let store = &self.store;
        let mut outcome = PullOutcome::default();

        // ── Folders ───────────────────────────────────────────────────────
        // A local folder that carries a cloud id follows the server: name,
        // memory switch and auto flag. A folder the server does not return was
        // deleted (or archived) on the website, so it goes away locally too —
        // without queueing a server delete, which would 404 forever.
        for folder in &store.folders().map_err(|error| error.to_string())? {
            let Some(cloud_id) = folder.cloud_id.as_deref() else {
                // The queue creates it; nothing to reconcile yet.
                continue;
            };
            if pending.blocks_folder(&folder.id) {
                continue;
            }
            match cloud_folders.iter().find(|cloud| cloud.id == cloud_id) {
                Some(cloud) => {
                    let memory = cloud.memory_mode() != "off";
                    if store
                        .apply_cloud_folder(&folder.id, &cloud.name, memory, cloud.auto)
                        .map_err(|error| error.to_string())?
                    {
                        outcome.changed = true;
                    }
                }
                None => {
                    if pending.blocks_cloud_folder(cloud_id) {
                        continue;
                    }
                    store
                        .forget_folder(&folder.id)
                        .map_err(|error| error.to_string())?;
                    outcome.changed = true;
                }
            }
        }

        // Folders the website added. Auto folders are only created locally when
        // an imported or moved meeting needs one.
        {
            let local_folders = store.folders().map_err(|error| error.to_string())?;
            let known: HashSet<&str> = local_folders
                .iter()
                .filter_map(|folder| folder.cloud_id.as_deref())
                .collect();
            for cloud in &cloud_folders {
                if cloud.auto || cloud.id.trim().is_empty() || known.contains(cloud.id.as_str()) {
                    continue;
                }
                if pending.blocks_cloud_folder(&cloud.id) {
                    continue;
                }
                store
                    .import_folder(&cloud.id, &cloud.name, cloud.memory_mode() != "off", false)
                    .map_err(|error| error.to_string())?;
                outcome.changed = true;
            }
        }

        // ── Meetings ──────────────────────────────────────────────────────
        let local_meetings = store.meetings().map_err(|error| error.to_string())?;
        for meeting in &local_meetings {
            let Some(cloud_id) = meeting.cloud_id.as_deref() else {
                continue;
            };
            // A meeting that never streamed is local only (memory off): never
            // touch it because of the server.
            if !meeting.cloud_started {
                continue;
            }
            if active_meeting == Some(meeting.id.as_str()) || pending.blocks_meeting(cloud_id) {
                continue;
            }
            match cloud_meetings.iter().find(|cloud| cloud.id == cloud_id) {
                Some(cloud) => {
                    if let Some(folder_id) = self.local_folder_for(
                        &pending,
                        &cloud_folders,
                        &cloud.folder_id,
                        Some(meeting),
                        &mut outcome,
                    )? && folder_id != meeting.folder
                    {
                        store
                            .move_to_folder(&meeting.id, Some(folder_id))
                            .map_err(|error| error.to_string())?;
                        outcome.changed = true;
                    }
                    let title = server_title(cloud);
                    if !title.is_empty() && title != meeting.title {
                        store
                            .rename(&meeting.id, title)
                            .map_err(|error| error.to_string())?;
                        outcome.changed = true;
                    }
                }
                None => {
                    // Deleted on the website. Only once it ended long enough ago
                    // that the server would have stored it in the first place.
                    let settled = meeting
                        .ended
                        .is_some_and(|ended| now.saturating_sub(ended) > DELETED_MEETING_GRACE_MS);
                    if settled {
                        store
                            .delete(&meeting.id)
                            .map_err(|error| error.to_string())?;
                        outcome.changed = true;
                    }
                }
            }
        }

        // ── Imports ───────────────────────────────────────────────────────
        {
            let mut known: HashSet<String> = local_meetings
                .iter()
                .flat_map(|meeting| [Some(meeting.id.as_str()), meeting.cloud_id.as_deref()])
                .flatten()
                .map(str::to_owned)
                .collect();
            for cloud in &cloud_meetings {
                if outcome.imported >= MAX_IMPORTS_PER_PULL {
                    break;
                }
                if !is_uuid(&cloud.id)
                    || cloud.status == "live"
                    || known.contains(cloud.id.as_str())
                    || pending.blocks_meeting(&cloud.id)
                {
                    continue;
                }
                let Some(folder_id) = self.local_folder_for(
                    &pending,
                    &cloud_folders,
                    &cloud.folder_id,
                    None,
                    &mut outcome,
                )?
                else {
                    continue;
                };
                let detail = match self.api.meeting(&cloud.id) {
                    Ok(detail) => detail,
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            meeting = %cloud.id,
                            "could not read a cloud meeting; skipping it this pull"
                        );
                        continue;
                    }
                };
                store
                    .save(&meeting_from_cloud(&detail, folder_id, now))
                    .map_err(|error| error.to_string())?;
                known.insert(cloud.id.clone());
                outcome.imported += 1;
                outcome.changed = true;
            }
        }

        Ok(outcome)
    }

    /// The local folder mirroring cloud folder `folder_cloud_id`, importing it
    /// (auto folders included) when it is not local yet.
    ///
    /// `meeting` is the local document being reconciled, when there is one: a
    /// quick meeting keeps its own hidden auto folder, which was never linked to
    /// the auto folder the stream created. That folder is linked here instead of
    /// importing a second hidden folder for the same meeting.
    fn local_folder_for(
        &self,
        pending: &CloudQueue,
        cloud_folders: &[CloudFolder],
        folder_cloud_id: &str,
        meeting: Option<&Meeting>,
        outcome: &mut PullOutcome,
    ) -> CloudResult<Option<String>> {
        let store = &self.store;
        let folder_cloud_id = folder_cloud_id.trim();
        if folder_cloud_id.is_empty() {
            return Ok(None);
        }
        let local = store.folders().map_err(|error| error.to_string())?;
        if let Some(folder) = local
            .iter()
            .find(|folder| folder.cloud_id.as_deref() == Some(folder_cloud_id))
        {
            return Ok(Some(folder.id.clone()));
        }
        if pending.blocks_cloud_folder(folder_cloud_id) {
            return Ok(None);
        }
        // Without the folder in the list the meeting keeps its current folder;
        // the next pull tries again (an archived folder is not in the list).
        let Some(cloud) = cloud_folders
            .iter()
            .find(|cloud| cloud.id == folder_cloud_id)
        else {
            return Ok(None);
        };
        if let Some(meeting) = meeting
            && let Some(current) = local
                .iter()
                .find(|folder| folder.id == meeting.folder)
                .filter(|folder| folder.auto && folder.cloud_id.is_none())
            && !pending.blocks_folder(&current.id)
            && cloud.auto
        {
            store
                .set_folder_cloud_id(&current.id, &cloud.id)
                .map_err(|error| error.to_string())?;
            outcome.changed = true;
            return Ok(Some(current.id.clone()));
        }
        let imported = store
            .import_folder(
                &cloud.id,
                &cloud.name,
                cloud.memory_mode() != "off",
                cloud.auto,
            )
            .map_err(|error| error.to_string())?;
        outcome.changed = true;
        Ok(Some(imported.id))
    }
}

/// The title the server shows: the app's title, else the AI topic title.
fn server_title(cloud: &CloudMeeting) -> String {
    let title = cloud.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    cloud.ai_title.trim().to_owned()
}

/// Build the local document for a meeting that only exists on the server.
fn meeting_from_cloud(cloud: &CloudMeeting, folder: String, now: u64) -> Meeting {
    let created = cloud
        .started
        .as_deref()
        .and_then(parse_rfc3339_millis)
        .unwrap_or(now);
    let title = server_title(cloud);
    let title = if title.is_empty() {
        Meeting::default_title(created)
    } else {
        title
    };
    let transcript = cloud
        .segments
        .iter()
        .map(|segment| TranscriptTurn {
            turn_id: segment.turn_id.clone(),
            text: segment.text.clone(),
            at: segment
                .at
                .as_deref()
                .and_then(parse_rfc3339_millis)
                .unwrap_or(created),
        })
        .collect();
    let mut views = BTreeMap::new();
    let mut answers = Vec::new();
    for answer in &cloud.answers {
        if answer.markdown.trim().is_empty() {
            continue;
        }
        if !answer.turn_id.is_empty() && !answer.view.trim().is_empty() {
            views.insert(answer.turn_id.clone(), answer.view.clone());
        }
        answers.push(Answer {
            turn_id: answer.turn_id.clone(),
            text: answer.markdown.clone(),
            view: answer.view.clone(),
            at: answer
                .at
                .as_deref()
                .and_then(parse_rfc3339_millis)
                .unwrap_or(created),
            sources: Vec::new(),
            confidence: None,
        });
    }
    Meeting {
        id: cloud.id.clone(),
        title,
        folder,
        created,
        ended: cloud.ended.as_deref().and_then(parse_rfc3339_millis),
        transcript,
        answers,
        topics: Vec::new(),
        mode: MeetingMode::default(),
        mode_changes: Vec::new(),
        views,
        cloud_id: Some(cloud.id.clone()),
        cloud_started: true,
    }
}

/// Parse the RFC 3339 timestamps fox-api writes (`2026-12-01T10:00:00.123456Z`,
/// also with a numeric offset) into Unix milliseconds.
///
/// The dependency tree has no date crate, and this is the only conversion the
/// app needs, so the civil-date arithmetic is inlined (Howard Hinnant's
/// `days_from_civil`, the inverse of the one in [`crate::meetings`]).
pub fn parse_rfc3339_millis(value: &str) -> Option<u64> {
    let value = value.trim();
    let (date, rest) = value.split_once(['T', 't'])?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let (time, offset_seconds) = split_zone(rest)?;
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (time, None),
    };
    let mut clock_parts = clock.split(':');
    let hour: i64 = clock_parts.next()?.parse().ok()?;
    let minute: i64 = clock_parts.next()?.parse().ok()?;
    let second: i64 = clock_parts.next()?.parse().ok()?;
    if clock_parts.next().is_some()
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }

    let millis = match fraction {
        Some(fraction) => {
            let digits: String = fraction.chars().take(3).collect();
            if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
                return None;
            }
            format!("{digits:0<3}").parse::<i64>().ok()?
        }
        None => 0,
    };

    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_seconds;
    u64::try_from(seconds * 1_000 + millis).ok()
}

/// Split `HH:MM:SS[.frac]<zone>` into the time and the zone offset in seconds.
fn split_zone(rest: &str) -> Option<(&str, i64)> {
    if let Some(time) = rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z')) {
        return Some((time, 0));
    }
    let index = rest.rfind(['+', '-'])?;
    let (time, zone) = rest.split_at(index);
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let zone = &zone[1..];
    let (hours, minutes) = zone.split_once(':').unwrap_or((zone, "00"));
    let hours: i64 = hours.parse().ok()?;
    let minutes: i64 = minutes.parse().ok()?;
    Some((time, sign * (hours * 3_600 + minutes * 60)))
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// A fake fox-api client: folders and meetings held in memory.
    #[derive(Default)]
    struct FakeApi {
        creates: AtomicU32,
        renames: AtomicU32,
        saves: AtomicU32,
        fail: AtomicBool,
        fail_folders: AtomicBool,
        fail_meetings: AtomicBool,
        delete_not_found: AtomicBool,
        meeting_folder: Mutex<String>,
        names: Mutex<Vec<String>>,
        costs: Mutex<Vec<(String, Option<bool>)>>,
        cloud_folders: Mutex<Vec<CloudFolder>>,
        cloud_meetings: Mutex<Vec<CloudMeeting>>,
        details: Mutex<HashMap<String, CloudMeeting>>,
        moved: Mutex<Vec<(String, String)>>,
        renamed: Mutex<Vec<(String, String)>>,
        deleted: Mutex<Vec<String>>,
    }

    impl FakeApi {
        fn set_fails(&self, fail: bool) {
            self.fail.store(fail, Ordering::Release);
        }

        fn set_list_failure(&self, folders: bool, meetings: bool) {
            self.fail_folders.store(folders, Ordering::Release);
            self.fail_meetings.store(meetings, Ordering::Release);
        }

        fn set_delete_not_found(&self, missing: bool) {
            self.delete_not_found.store(missing, Ordering::Release);
        }

        fn set_folders(&self, folders: Vec<CloudFolder>) {
            *self.cloud_folders.lock().expect("cloud folders") = folders;
        }

        fn set_meetings(&self, meetings: Vec<CloudMeeting>) {
            *self.cloud_meetings.lock().expect("cloud meetings") = meetings;
        }

        fn add_meeting(&self, meeting: CloudMeeting) {
            self.cloud_meetings
                .lock()
                .expect("cloud meetings")
                .push(meeting.clone());
            self.details
                .lock()
                .expect("details")
                .insert(meeting.id.clone(), meeting);
        }

        fn moved(&self) -> Vec<(String, String)> {
            self.moved.lock().expect("moved").clone()
        }

        fn renamed(&self) -> Vec<(String, String)> {
            self.renamed.lock().expect("renamed").clone()
        }

        fn deleted(&self) -> Vec<String> {
            self.deleted.lock().expect("deleted").clone()
        }

        fn offline(&self) -> bool {
            self.fail.load(Ordering::Acquire)
        }
    }

    impl CloudApi for FakeApi {
        fn create_folder(&self, name: &str) -> CloudResult<CloudFolder> {
            if self.offline() {
                return Err("offline".to_owned().into());
            }
            self.creates.fetch_add(1, Ordering::Relaxed);
            self.names.lock().expect("names").push(name.to_owned());
            Ok(CloudFolder {
                id: "3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(),
                name: name.to_owned(),
                memory_mode: "on".to_owned(),
                ..CloudFolder::default()
            })
        }

        fn rename_folder(
            &self,
            id: &str,
            name: &str,
            memory: Option<bool>,
        ) -> CloudResult<CloudFolder> {
            if self.offline() {
                return Err("offline".to_owned().into());
            }
            self.renames.fetch_add(1, Ordering::Relaxed);
            self.costs
                .lock()
                .expect("costs")
                .push((name.to_owned(), memory));
            Ok(CloudFolder {
                id: id.to_owned(),
                name: name.to_owned(),
                memory_mode: if memory == Some(false) { "off" } else { "on" }.to_owned(),
                ..CloudFolder::default()
            })
        }

        fn delete_folder(&self, _id: &str) -> CloudResult<()> {
            Ok(())
        }

        fn save_folder_as_folder(&self, id: &str, name: &str) -> CloudResult<CloudFolder> {
            self.saves.fetch_add(1, Ordering::Relaxed);
            Ok(CloudFolder {
                id: id.to_owned(),
                name: name.to_owned(),
                ..CloudFolder::default()
            })
        }

        fn meeting_folder(&self, _meeting_id: &str) -> CloudResult<String> {
            Ok(self.meeting_folder.lock().expect("meeting folder").clone())
        }

        fn folders(&self) -> CloudResult<Vec<CloudFolder>> {
            if self.offline() || self.fail_folders.load(Ordering::Acquire) {
                return Err("offline".to_owned().into());
            }
            Ok(self.cloud_folders.lock().expect("cloud folders").clone())
        }

        fn meetings(&self) -> CloudResult<Vec<CloudMeeting>> {
            if self.offline() || self.fail_meetings.load(Ordering::Acquire) {
                return Err("offline".to_owned().into());
            }
            Ok(self.cloud_meetings.lock().expect("cloud meetings").clone())
        }

        fn meeting(&self, meeting_id: &str) -> CloudResult<CloudMeeting> {
            if self.offline() {
                return Err("offline".to_owned().into());
            }
            self.details
                .lock()
                .expect("details")
                .get(meeting_id)
                .cloned()
                .ok_or_else(|| CloudError::NotFound("meeting_not_found".to_owned()))
        }

        fn move_meeting(&self, meeting_id: &str, folder_id: &str) -> CloudResult<CloudMeeting> {
            if self.offline() {
                return Err("offline".to_owned().into());
            }
            self.moved
                .lock()
                .expect("moved")
                .push((meeting_id.to_owned(), folder_id.to_owned()));
            Ok(CloudMeeting {
                id: meeting_id.to_owned(),
                folder_id: folder_id.to_owned(),
                status: "ended".to_owned(),
                ..CloudMeeting::default()
            })
        }

        fn delete_meeting(&self, meeting_id: &str) -> CloudResult<()> {
            if self.offline() {
                return Err("offline".to_owned().into());
            }
            if self.delete_not_found.load(Ordering::Acquire) {
                return Err(CloudError::NotFound("meeting_not_found".to_owned()));
            }
            self.deleted
                .lock()
                .expect("deleted")
                .push(meeting_id.to_owned());
            Ok(())
        }

        fn rename_meeting(&self, meeting_id: &str, title: &str) -> CloudResult<CloudMeeting> {
            if self.offline() {
                return Err("offline".to_owned().into());
            }
            self.renamed
                .lock()
                .expect("renamed")
                .push((meeting_id.to_owned(), title.to_owned()));
            Ok(CloudMeeting {
                id: meeting_id.to_owned(),
                title: title.to_owned(),
                status: "ended".to_owned(),
                ..CloudMeeting::default()
            })
        }
    }

    fn store() -> (tempfile::TempDir, MeetingStore) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let store = MeetingStore::new(dir.path().join("meetings"));
        (dir, store)
    }

    fn make_client(
        dir: &tempfile::TempDir,
        store: &MeetingStore,
        api: Arc<FakeApi>,
    ) -> CloudClient {
        CloudClient::new(api, store.clone(), dir.path().join("cloud-queue.json"))
    }

    /// A time after the queue's enqueue timestamp, so a flush is due.
    fn due_now() -> u64 {
        now_millis() + 60_000
    }

    fn folder_named(folders: Vec<crate::meetings::Folder>, name: &str) -> crate::meetings::Folder {
        folders
            .into_iter()
            .find(|folder| folder.name == name)
            .unwrap_or_else(|| panic!("no folder named {name}"))
    }

    #[test]
    fn enqueueing_the_same_change_twice_keeps_one_operation() {
        let mut queue = CloudQueue::default();
        queue.enqueue(
            CloudOp::CreateFolder {
                local_id: "f-1".to_owned(),
                name: "Work".to_owned(),
            },
            1_000,
        );
        queue.enqueue(
            CloudOp::CreateFolder {
                local_id: "f-1".to_owned(),
                name: "Work".to_owned(),
            },
            1_100,
        );
        assert_eq!(queue.len(), 1, "same folder, same operation");

        // A later rename replaces the create for that folder (it creates when
        // there is no cloud id yet).
        queue.enqueue(
            CloudOp::RenameFolder {
                local_id: "f-1".to_owned(),
                name: "Job".to_owned(),
            },
            1_200,
        );
        assert_eq!(queue.len(), 1);
        assert!(matches!(
            queue.due(1_200),
            Some(CloudOp::RenameFolder { name, .. }) if name == "Job"
        ));
    }

    #[test]
    fn failures_back_off_and_success_removes_the_operation() {
        let (dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        let api = Arc::new(FakeApi::default());
        api.set_fails(true);
        let client = make_client(&dir, &store, Arc::clone(&api));
        client.enqueue_create(&work.id, "Work");

        let start = due_now();
        client.flush(start);
        assert_eq!(api.creates.load(Ordering::Relaxed), 0);
        assert_eq!(client.pending(), 1, "the operation stays queued");

        // Before the backoff time nothing runs.
        client.flush(start + backoff(1).as_millis() as u64 - 1);
        assert_eq!(api.creates.load(Ordering::Relaxed), 0);
        assert_eq!(client.pending(), 1);

        // At the backoff time it tries again, then succeeds once the API is up.
        let second = start + backoff(1).as_millis() as u64;
        api.set_fails(false);
        client.flush(second);
        assert_eq!(api.creates.load(Ordering::Relaxed), 1);
        assert_eq!(client.pending(), 0, "success clears the queue");
        let linked = store
            .folder(&work.id)
            .expect("folder")
            .expect("the folder still exists");
        assert_eq!(
            linked.cloud_id.as_deref(),
            Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301")
        );
    }

    #[test]
    fn the_backoff_grows_and_is_capped() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(2), Duration::from_secs(2));
        assert_eq!(backoff(3), Duration::from_secs(4));
        assert_eq!(backoff(10), MAX_BACKOFF);
    }

    #[test]
    fn the_queue_survives_a_restart() {
        let (dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));
        client.enqueue_create(&work.id, "Work");
        assert_eq!(client.pending(), 1);

        // A fresh client reads the same on-disk queue.
        let reloaded = make_client(&dir, &store, Arc::clone(&api));
        assert_eq!(reloaded.pending(), 1);
        reloaded.flush(due_now());
        assert_eq!(reloaded.pending(), 0);
        assert_eq!(api.creates.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_create_after_a_race_renames_instead_of_duplicating() {
        // The bounded pre-start create can finish just after its timeout and
        // store the cloud id itself. The queued create must then rename, not
        // create a second folder.
        let (dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        store
            .set_folder_cloud_id(&work.id, "3f2504e0-4f89-41d3-9a0c-0305e82c3301")
            .expect("link");
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));
        client.enqueue_create(&work.id, "Work");
        client.flush(due_now());
        assert_eq!(client.pending(), 0);
        assert_eq!(api.creates.load(Ordering::Relaxed), 0, "no second folder");
        assert_eq!(api.renames.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn memory_switch_renames_the_cloud_folder_with_memory_mode() {
        let (dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        store
            .set_folder_cloud_id(&work.id, "3f2504e0-4f89-41d3-9a0c-0305e82c3301")
            .expect("link");
        store.set_folder_memory(&work.id, false).expect("memory");
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));
        client.enqueue_memory(&work.id, false);
        client.flush(due_now());
        assert_eq!(client.pending(), 0);
        let costs = api.costs.lock().expect("costs").clone();
        assert_eq!(costs, vec![("Work".to_owned(), Some(false))]);
    }

    #[test]
    fn save_as_folder_of_a_streamed_meeting_uses_the_meetings_cloud_folder() {
        let (dir, store) = store();
        let meeting = store.create_quick("Interview", 1_000).expect("meeting");
        let folder = store
            .save_as_folder(&meeting.id, "Interviews")
            .expect("save as folder");
        let api = Arc::new(FakeApi::default());
        *api.meeting_folder.lock().expect("meeting folder") =
            "3f2504e0-4f89-41d3-9a0c-0305e82c3309".to_owned();
        let client = make_client(&dir, &store, Arc::clone(&api));

        client.enqueue_save_as_folder(&folder.id, None, meeting.cloud_id.as_deref(), "Interviews");
        client.flush(due_now());
        assert_eq!(api.saves.load(Ordering::Relaxed), 1);
        assert_eq!(api.creates.load(Ordering::Relaxed), 0, "no second folder");
        let linked = store.folder(&folder.id).expect("folder").expect("exists");
        assert_eq!(
            linked.cloud_id.as_deref(),
            Some("3f2504e0-4f89-41d3-9a0c-0305e82c3309")
        );
    }

    #[test]
    fn save_as_folder_without_a_stream_creates_a_named_folder() {
        let (dir, store) = store();
        let meeting = store.create_quick("Interview", 1_000).expect("meeting");
        let folder = store
            .save_as_folder(&meeting.id, "Interviews")
            .expect("save as folder");
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));
        client.enqueue_save_as_folder(&folder.id, None, None, "Interviews");
        client.flush(due_now());
        assert_eq!(api.creates.load(Ordering::Relaxed), 1);
        assert_eq!(api.saves.load(Ordering::Relaxed), 0);
    }

    // ── Meeting push ops ──────────────────────────────────────────────────

    const CLOUD_WORK: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    const CLOUD_PERSONAL: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3302";
    const CLOUD_AUTO: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3303";
    const CLOUD_MEETING: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3309";
    const CLOUD_MEETING_TWO: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3310";

    fn cloud_folder(id: &str, name: &str, auto: bool, memory: bool) -> CloudFolder {
        CloudFolder {
            id: id.to_owned(),
            name: name.to_owned(),
            auto,
            memory_mode: if memory { "on" } else { "off" }.to_owned(),
            ..CloudFolder::default()
        }
    }

    fn cloud_meeting(id: &str, folder_id: &str, title: &str) -> CloudMeeting {
        CloudMeeting {
            id: id.to_owned(),
            folder_id: folder_id.to_owned(),
            title: title.to_owned(),
            status: "ended".to_owned(),
            started: Some("2026-12-01T10:00:00Z".to_owned()),
            ended: Some("2026-12-01T11:00:00Z".to_owned()),
            ..CloudMeeting::default()
        }
    }

    /// A local folder that the cloud knows about.
    fn linked_folder(store: &MeetingStore, name: &str, cloud_id: &str) -> crate::meetings::Folder {
        let folder = folder_named(store.create_folder(name).expect("folder"), name);
        store
            .set_folder_cloud_id(&folder.id, cloud_id)
            .expect("link")
            .expect("folder exists")
    }

    /// A local meeting that streamed to the cloud under `cloud_meeting`.
    fn streamed_meeting(
        store: &MeetingStore,
        title: &str,
        folder_id: &str,
        cloud_meeting: &str,
    ) -> Meeting {
        let meeting = store
            .create_in_folder(title, folder_id, 1_000)
            .expect("meeting");
        let mut meeting = store.mark_cloud_started(&meeting.id).expect("started");
        meeting.cloud_id = Some(cloud_meeting.to_owned());
        store.save(&meeting).expect("save");
        meeting
    }

    #[test]
    fn a_meeting_delete_is_queued_and_a_404_counts_as_success() {
        let (dir, store) = store();
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));

        api.set_delete_not_found(true);
        client.enqueue_delete_meeting(CLOUD_MEETING);
        client.flush(due_now());
        assert_eq!(client.pending(), 0, "already gone is success");
        assert!(api.deleted().is_empty());

        api.set_delete_not_found(false);
        client.enqueue_delete_meeting(CLOUD_MEETING_TWO);
        client.flush(due_now());
        assert_eq!(client.pending(), 0);
        assert_eq!(api.deleted(), vec![CLOUD_MEETING_TWO.to_owned()]);
    }

    #[test]
    fn renaming_and_moving_a_meeting_use_the_meeting_endpoints() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let meeting = streamed_meeting(&store, "Interview", &work.id, CLOUD_MEETING);
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));

        client.enqueue_rename_meeting(CLOUD_MEETING, "Interview with Ana");
        client.enqueue_move_meeting(CLOUD_MEETING, &work.id);
        assert_eq!(client.pending(), 2, "rename and move do not share a key");

        client.flush(due_now());
        assert_eq!(client.pending(), 0);
        assert_eq!(
            api.renamed(),
            vec![(CLOUD_MEETING.to_owned(), "Interview with Ana".to_owned())]
        );
        assert_eq!(
            api.moved(),
            vec![(CLOUD_MEETING.to_owned(), CLOUD_WORK.to_owned())]
        );
        assert_eq!(
            store.load(&meeting.id).expect("load").title,
            "Interview",
            "the local document is never rewritten by the push"
        );
    }

    #[test]
    fn a_move_waits_for_the_folders_cloud_id() {
        let (dir, store) = store();
        let planning = folder_named(store.create_folder("Planning").expect("folder"), "Planning");
        let meeting = streamed_meeting(&store, "Weekly", &planning.id, CLOUD_MEETING);
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));

        client.enqueue_move_meeting(&meeting.cloud_id.clone().expect("id"), &planning.id);
        let start = due_now();
        client.flush(start);
        assert_eq!(client.pending(), 1, "retried until the folder exists");
        assert!(api.moved().is_empty());

        store
            .set_folder_cloud_id(&planning.id, CLOUD_PERSONAL)
            .expect("link");
        client.flush(start + backoff(1).as_millis() as u64);
        assert_eq!(client.pending(), 0);
        assert_eq!(
            api.moved(),
            vec![(CLOUD_MEETING.to_owned(), CLOUD_PERSONAL.to_owned())]
        );
    }

    #[test]
    fn deleting_a_meeting_drops_its_pending_rename_and_move() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let api = Arc::new(FakeApi::default());
        let client = make_client(&dir, &store, Arc::clone(&api));

        client.enqueue_rename_meeting(CLOUD_MEETING, "Renamed");
        client.enqueue_move_meeting(CLOUD_MEETING, &work.id);
        client.enqueue_save_as_folder(&work.id, None, Some(CLOUD_MEETING), "Work");
        assert_eq!(client.pending(), 3);

        client.enqueue_delete_meeting(CLOUD_MEETING);
        assert_eq!(client.pending(), 1, "only the delete is left");
        client.flush(due_now());
        assert!(api.renamed().is_empty());
        assert!(api.moved().is_empty());
        assert_eq!(api.deleted(), vec![CLOUD_MEETING.to_owned()]);
    }

    #[test]
    fn the_save_as_folder_key_does_not_collide_with_meeting_edits() {
        let mut queue = CloudQueue::default();
        queue.enqueue(
            CloudOp::SaveMeetingAsFolder {
                meeting_id: CLOUD_MEETING.to_owned(),
                local_id: "f-1".to_owned(),
                name: "Interview".to_owned(),
            },
            1_000,
        );
        queue.enqueue(
            CloudOp::RenameMeeting {
                meeting_id: CLOUD_MEETING.to_owned(),
                title: "New".to_owned(),
            },
            1_000,
        );
        queue.enqueue(
            CloudOp::MoveMeeting {
                meeting_id: CLOUD_MEETING.to_owned(),
                local_folder_id: "f-2".to_owned(),
            },
            1_000,
        );
        queue.enqueue(
            CloudOp::DeleteMeeting {
                meeting_id: CLOUD_MEETING_TWO.to_owned(),
            },
            1_000,
        );
        assert_eq!(queue.len(), 4, "three distinct keys for one meeting");
        queue.enqueue(
            CloudOp::DeleteMeeting {
                meeting_id: CLOUD_MEETING.to_owned(),
            },
            1_000,
        );
        assert_eq!(queue.len(), 2, "the delete dropped that meeting's edits");
        assert!(queue.blocks_meeting(CLOUD_MEETING));
        assert!(queue.blocks_meeting(CLOUD_MEETING_TWO));
    }

    #[test]
    fn old_queue_files_still_load() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("cloud-queue.json");
        fs::write(
            &path,
            r#"{"ops":[
                {"op":{"kind":"create_folder","local_id":"f-1","name":"Work"},"attempts":2,"next_at":5},
                {"op":{"kind":"save_meeting_as_folder","meeting_id":"m-1","local_id":"f-2","name":"X"}}
            ]}"#,
        )
        .expect("old queue");

        let queue = CloudQueue::load(&path);
        assert_eq!(queue.len(), 2, "no operation is dropped");
        assert_eq!(queue.ops[0].attempts, 2);
        assert_eq!(queue.ops[1].attempts, 0, "missing fields default");

        // The new variants round-trip through the same file.
        let mut queue = queue;
        queue.enqueue(
            CloudOp::MoveMeeting {
                meeting_id: "m-2".to_owned(),
                local_folder_id: "f-1".to_owned(),
            },
            1_000,
        );
        queue.save(&path).expect("save");
        assert_eq!(CloudQueue::load(&path), queue);
    }

    // ── Pull ─────────────────────────────────────────────────────────────

    #[test]
    fn pull_takes_a_renamed_folders_name_memory_and_auto_flag() {
        let (dir, store) = store();
        let meeting = store.create_quick("Interview", 1_000).expect("meeting");
        // The meeting's hidden auto folder was saved as a folder on the website.
        store
            .set_folder_cloud_id(&meeting.folder, CLOUD_AUTO)
            .expect("link");
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![cloud_folder(CLOUD_AUTO, "Interviews", false, false)]);
        let client = make_client(&dir, &store, Arc::clone(&api));

        let outcome = client.pull(None, due_now()).expect("pull");
        assert!(outcome.changed);
        assert_eq!(outcome.imported, 0);
        let folder = store
            .folder(&meeting.folder)
            .expect("folder")
            .expect("exists");
        assert_eq!(folder.name, "Interviews");
        assert!(!folder.memory, "memory_mode off means memory off");
        assert!(!folder.auto, "the website made it a visible folder");
        assert_eq!(client.pending(), 0, "no server op is queued");

        // Nothing changed the second time, so the UI is not refreshed again.
        assert!(!client.pull(None, due_now()).expect("second pull").changed);
    }

    #[test]
    fn pull_deletes_a_folder_the_server_no_longer_has_and_keeps_its_meetings() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let meeting = store
            .create_in_folder("Weekly", &work.id, 1_000)
            .expect("meeting");
        let api = Arc::new(FakeApi::default());
        // The folder is gone from the server list (deleted or archived there).
        let client = make_client(&dir, &store, Arc::clone(&api));

        let outcome = client.pull(None, due_now()).expect("pull");
        assert!(outcome.changed);
        assert!(
            store.folder(&work.id).expect("folder").is_none(),
            "the folder went away locally"
        );
        let kept = store.load(&meeting.id).expect("the meeting is kept");
        assert_ne!(kept.folder, work.id);
        let auto = store
            .folder(&kept.folder)
            .expect("folder")
            .expect("the meeting got a hidden auto folder");
        assert!(auto.auto);
        assert_eq!(client.pending(), 0, "no server delete is queued");
    }

    #[test]
    fn pull_creates_a_folder_added_on_the_website_but_not_auto_folders() {
        let (dir, store) = store();
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![
            cloud_folder(CLOUD_WORK, "Planning", false, false),
            cloud_folder(CLOUD_AUTO, "Some meeting", true, true),
        ]);
        let client = make_client(&dir, &store, Arc::clone(&api));

        assert!(client.pull(None, due_now()).expect("pull").changed);
        let folders = store.folders().expect("folders");
        let planning = folder_named(folders.clone(), "Planning");
        assert_eq!(planning.cloud_id.as_deref(), Some(CLOUD_WORK));
        assert!(!planning.memory);
        assert!(!planning.auto);
        assert!(
            !folders
                .iter()
                .any(|folder| folder.cloud_id.as_deref() == Some(CLOUD_AUTO)),
            "auto folders are only created for a meeting that needs one"
        );
    }

    #[test]
    fn pull_moves_and_retitles_a_meeting_changed_on_the_website() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let personal = linked_folder(&store, "Personal", CLOUD_PERSONAL);
        let meeting = streamed_meeting(&store, "Old title", &work.id, CLOUD_MEETING);
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![
            cloud_folder(CLOUD_WORK, "Work", false, true),
            cloud_folder(CLOUD_PERSONAL, "Personal", false, true),
        ]);
        api.set_meetings(vec![cloud_meeting(
            CLOUD_MEETING,
            CLOUD_PERSONAL,
            "New title",
        )]);
        let client = make_client(&dir, &store, Arc::clone(&api));

        let outcome = client.pull(None, due_now()).expect("pull");
        assert!(outcome.changed);
        let moved = store.load(&meeting.id).expect("load");
        assert_eq!(moved.folder, personal.id);
        assert_eq!(moved.title, "New title");
        assert_eq!(client.pending(), 0, "pull never queues a server op");
    }

    #[test]
    fn pull_deletes_a_meeting_gone_from_the_server_only_once_it_settled() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let now = due_now();
        let settled = streamed_meeting(&store, "Settled", &work.id, CLOUD_MEETING);
        let recent = streamed_meeting(&store, "Recent", &work.id, CLOUD_MEETING_TWO);
        let mut ended = store.load(&settled.id).expect("load");
        ended.ended = Some(now - 11 * 60 * 1_000);
        store.save(&ended).expect("save");
        let mut ended = store.load(&recent.id).expect("load");
        ended.ended = Some(now - 60 * 1_000);
        store.save(&ended).expect("save");
        // A meeting that only lives locally (memory off) and one that is
        // currently being recorded must both survive.
        let local_only = store.create_quick("Local", 1_000).expect("meeting");
        let active = streamed_meeting(
            &store,
            "Live",
            &work.id,
            "3f2504e0-4f89-41d3-9a0c-0305e82c3311",
        );

        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![cloud_folder(CLOUD_WORK, "Work", false, true)]);
        let client = make_client(&dir, &store, Arc::clone(&api));

        let outcome = client
            .pull(Some(&active.id), now)
            .expect("pull with the server listing no meetings");
        assert!(outcome.changed);
        assert!(
            matches!(
                store.load(&settled.id),
                Err(crate::meetings::MeetingError::NotFound(_))
            ),
            "the settled meeting was deleted on the website"
        );
        assert!(store.load(&recent.id).is_ok(), "too recent to be sure");
        assert!(store.load(&active.id).is_ok(), "the active meeting is kept");
        assert!(
            store.load(&local_only.id).is_ok(),
            "memory-off meetings stay"
        );
    }

    #[test]
    fn pull_imports_a_server_only_meeting_with_its_transcript_and_answers() {
        let (dir, store) = store();
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![cloud_folder(CLOUD_WORK, "Work", false, true)]);
        let mut detail = cloud_meeting(CLOUD_MEETING, CLOUD_WORK, "Kickoff");
        detail.title = String::new();
        detail.ai_title = "Kickoff (AI)".to_owned();
        detail.segments = vec![
            foxai_core::api::CloudSegment {
                turn_id: "t1".to_owned(),
                text: "Hello".to_owned(),
                at: Some("2026-12-01T10:00:05Z".to_owned()),
            },
            foxai_core::api::CloudSegment {
                turn_id: "t2".to_owned(),
                text: "World".to_owned(),
                at: Some("2026-12-01T10:00:09Z".to_owned()),
            },
        ];
        detail.answers = vec![foxai_core::api::CloudAnswer {
            turn_id: "t1".to_owned(),
            view: "say".to_owned(),
            markdown: "Hi there".to_owned(),
            at: Some("2026-12-01T10:00:06Z".to_owned()),
        }];
        api.add_meeting(detail);
        let client = make_client(&dir, &store, Arc::clone(&api));

        let outcome = client.pull(None, due_now()).expect("pull");
        assert_eq!(outcome.imported, 1);
        let imported = store.load(CLOUD_MEETING).expect("imported meeting");
        assert_eq!(imported.title, "Kickoff (AI)", "ai_title is the fallback");
        assert_eq!(imported.cloud_id.as_deref(), Some(CLOUD_MEETING));
        assert!(imported.cloud_started);
        assert_eq!(imported.created, 1_796_119_200_000);
        assert_eq!(imported.ended, Some(1_796_122_800_000));
        assert_eq!(imported.transcript.len(), 2);
        assert_eq!(imported.transcript[0].text, "Hello");
        assert_eq!(imported.transcript[0].at, 1_796_119_205_000);
        assert_eq!(imported.answers.len(), 1);
        assert_eq!(imported.answers[0].text, "Hi there");
        assert_eq!(imported.answers[0].view, "say");
        assert_eq!(imported.views.get("t1").map(String::as_str), Some("say"));
        let folder = store
            .folder(&imported.folder)
            .expect("folder")
            .expect("the cloud folder was created locally");
        assert_eq!(folder.cloud_id.as_deref(), Some(CLOUD_WORK));
        assert_eq!(client.pending(), 0, "an import is not an outbound op");

        // A second pull neither duplicates nor rewrites it.
        assert!(!client.pull(None, due_now()).expect("pull again").changed);
        assert_eq!(store.meetings().expect("meetings").len(), 1);
    }

    #[test]
    fn pull_skips_a_live_meeting_and_caps_the_imports() {
        let (dir, store) = store();
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![cloud_folder(CLOUD_AUTO, "Auto", true, true)]);
        let mut meetings = Vec::new();
        for index in 0..(MAX_IMPORTS_PER_PULL + 3) {
            let id = format!("3f2504e0-4f89-41d3-9a0c-{index:012}");
            let mut meeting = cloud_meeting(&id, CLOUD_AUTO, "Imported");
            if index == 0 {
                meeting.status = "live".to_owned();
            }
            meetings.push(meeting.clone());
            api.add_meeting(meeting);
        }
        api.set_meetings(meetings);
        let client = make_client(&dir, &store, Arc::clone(&api));

        let first = client.pull(None, due_now()).expect("pull");
        assert_eq!(first.imported, MAX_IMPORTS_PER_PULL, "one pull is capped");
        let second = client.pull(None, due_now()).expect("second pull");
        assert_eq!(second.imported, 2, "the live one is never imported");
        assert_eq!(
            store.meetings().expect("meetings").len(),
            MAX_IMPORTS_PER_PULL + 2
        );
    }

    #[test]
    fn a_pending_local_change_wins_over_the_server() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let meeting = streamed_meeting(&store, "Local title", &work.id, CLOUD_MEETING);
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![cloud_folder(CLOUD_WORK, "Server name", false, true)]);
        api.set_meetings(vec![cloud_meeting(
            CLOUD_MEETING,
            CLOUD_WORK,
            "Server title",
        )]);
        let client = make_client(&dir, &store, Arc::clone(&api));

        client.enqueue_rename(&work.id, "Work");
        client.enqueue_rename_meeting(CLOUD_MEETING, "Local title");

        assert!(!client.pull(None, due_now()).expect("pull").changed);
        assert_eq!(
            store
                .folder(&work.id)
                .expect("folder")
                .expect("exists")
                .name,
            "Work"
        );
        assert_eq!(store.load(&meeting.id).expect("load").title, "Local title");
    }

    #[test]
    fn a_failing_list_call_changes_nothing() {
        let (dir, store) = store();
        let work = linked_folder(&store, "Work", CLOUD_WORK);
        let meeting = streamed_meeting(&store, "Old title", &work.id, CLOUD_MEETING);
        let api = Arc::new(FakeApi::default());
        api.set_folders(vec![cloud_folder(CLOUD_WORK, "Server name", false, false)]);
        api.set_meetings(vec![cloud_meeting(
            CLOUD_MEETING,
            CLOUD_WORK,
            "Server title",
        )]);
        let client = make_client(&dir, &store, Arc::clone(&api));

        api.set_list_failure(true, false);
        assert!(client.pull(None, due_now()).is_err());
        api.set_list_failure(false, true);
        assert!(
            client.pull(None, due_now()).is_err(),
            "a meetings failure aborts the whole pull"
        );

        let folder = store.folder(&work.id).expect("folder").expect("exists");
        assert_eq!(folder.name, "Work", "the folder was not renamed");
        assert!(folder.memory);
        assert_eq!(
            store.load(&meeting.id).expect("load").title,
            "Old title",
            "the meeting was not retitled"
        );
        assert_eq!(client.pending(), 0, "nothing was queued either");
    }

    #[test]
    fn rfc3339_timestamps_parse_to_unix_millis() {
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_millis("2026-12-01T10:00:00Z"),
            Some(1_796_119_200_000)
        );
        assert_eq!(
            parse_rfc3339_millis("2026-12-01T10:00:00.123456Z"),
            Some(1_796_119_200_123)
        );
        assert_eq!(
            parse_rfc3339_millis("2026-12-01T12:00:00+02:00"),
            Some(1_796_119_200_000)
        );
        assert_eq!(parse_rfc3339_millis("not a date"), None);
        assert_eq!(parse_rfc3339_millis("2026-13-01T10:00:00Z"), None);
    }
}
