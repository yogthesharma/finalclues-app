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

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use foxai_core::api::CloudFolder;
use foxai_core::auth::AuthManager;
use serde::{Deserialize, Serialize};

use crate::meetings::{MeetingStore, is_uuid, now_millis};

/// File name of the durable pending queue under the data directory.
const QUEUE_FILE: &str = "cloud-queue.json";
/// Longest backoff between two attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// The cloud API the sync queue talks to.
///
/// It is synchronous on purpose: the queue runs on its own background thread
/// and tests inject a fake without a runtime. [`AuthCloudApi`] bridges to the
/// async fox-api client.
pub trait CloudApi: Send + Sync {
    /// Create a named cloud folder.
    fn create_folder(&self, name: &str) -> Result<CloudFolder, String>;
    /// Rename a cloud folder, optionally changing its memory mode.
    fn rename_folder(
        &self,
        id: &str,
        name: &str,
        memory: Option<bool>,
    ) -> Result<CloudFolder, String>;
    /// Delete a cloud folder; the server keeps its meetings.
    fn delete_folder(&self, id: &str) -> Result<(), String>;
    /// Name an existing auto folder (save-as-folder).
    fn save_folder_as_folder(&self, id: &str, name: &str) -> Result<CloudFolder, String>;
    /// The cloud folder a meeting currently belongs to.
    fn meeting_folder(&self, meeting_id: &str) -> Result<String, String>;
    /// Every cloud folder, including hidden auto folders.
    fn folders(&self) -> Result<Vec<CloudFolder>, String>;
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
        future: impl std::future::Future<Output = Result<T, foxai_core::auth::AuthError>>,
    ) -> Result<T, String> {
        tauri::async_runtime::block_on(future).map_err(|error| error.to_string())
    }
}

impl CloudApi for AuthCloudApi {
    fn create_folder(&self, name: &str) -> Result<CloudFolder, String> {
        self.run(self.auth.create_cloud_folder(name))
    }

    fn rename_folder(
        &self,
        id: &str,
        name: &str,
        memory: Option<bool>,
    ) -> Result<CloudFolder, String> {
        let mode = memory.map(|memory| if memory { "on" } else { "off" });
        self.run(self.auth.rename_cloud_folder(id, name, mode))
    }

    fn delete_folder(&self, id: &str) -> Result<(), String> {
        self.run(self.auth.delete_cloud_folder(id))
    }

    fn save_folder_as_folder(&self, id: &str, name: &str) -> Result<CloudFolder, String> {
        self.run(self.auth.save_cloud_folder_as_folder(id, name))
    }

    fn meeting_folder(&self, meeting_id: &str) -> Result<String, String> {
        let meeting = self.run(self.auth.cloud_meeting(meeting_id))?;
        if meeting.folder_id.trim().is_empty() {
            return Err("the meeting has no folder yet".to_owned());
        }
        Ok(meeting.folder_id)
    }

    fn folders(&self) -> Result<Vec<CloudFolder>, String> {
        self.run(self.auth.cloud_folders())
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
}

impl CloudOp {
    /// The deduplication key: one pending change per folder or meeting.
    pub fn key(&self) -> String {
        match self {
            Self::SaveMeetingAsFolder { meeting_id, .. } => format!("meeting:{meeting_id}"),
            Self::CreateFolder { local_id, .. }
            | Self::RenameFolder { local_id, .. }
            | Self::SetMemory { local_id, .. }
            | Self::DeleteFolder { local_id, .. }
            | Self::SaveFolderAsFolder { local_id, .. } => format!("folder:{local_id}"),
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
    pub fn enqueue(&mut self, op: CloudOp, now: u64) {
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
    pub fn create_now(&self, name: &str) -> Result<CloudFolder, String> {
        self.api.create_folder(name)
    }

    /// List the user's cloud folders, including hidden auto folders.
    pub fn list_folders(&self) -> Result<Vec<CloudFolder>, String> {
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
                    tracing::warn!(error, op = ?op.key(), "cloud folder sync failed; will retry");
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
fn run(api: &dyn CloudApi, store: &MeetingStore, op: &CloudOp) -> Result<(), String> {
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
                .map_err(|error| error.to_string())
                .map(|_| ())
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
                .map_err(|error| error.to_string())
                .map(|_| ())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// A fake fox-api folder client.
    #[derive(Default)]
    struct FakeApi {
        creates: AtomicU32,
        renames: AtomicU32,
        saves: AtomicU32,
        fail: AtomicBool,
        meeting_folder: Mutex<String>,
        names: Mutex<Vec<String>>,
        costs: Mutex<Vec<(String, Option<bool>)>>,
    }

    impl FakeApi {
        fn set_fails(&self, fail: bool) {
            self.fail.store(fail, Ordering::Release);
        }
    }

    impl CloudApi for FakeApi {
        fn create_folder(&self, name: &str) -> Result<CloudFolder, String> {
            if self.fail.load(Ordering::Acquire) {
                return Err("offline".to_owned());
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
        ) -> Result<CloudFolder, String> {
            if self.fail.load(Ordering::Acquire) {
                return Err("offline".to_owned());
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

        fn delete_folder(&self, _id: &str) -> Result<(), String> {
            Ok(())
        }

        fn save_folder_as_folder(&self, id: &str, name: &str) -> Result<CloudFolder, String> {
            self.saves.fetch_add(1, Ordering::Relaxed);
            Ok(CloudFolder {
                id: id.to_owned(),
                name: name.to_owned(),
                ..CloudFolder::default()
            })
        }

        fn meeting_folder(&self, _meeting_id: &str) -> Result<String, String> {
            Ok(self.meeting_folder.lock().expect("meeting folder").clone())
        }

        fn folders(&self) -> Result<Vec<CloudFolder>, String> {
            Ok(Vec::new())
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
}
