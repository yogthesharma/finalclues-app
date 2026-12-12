//! Local meeting storage.
//!
//! Meetings are small JSON documents under
//! [`foxai_core::paths::data_dir()`]`/meetings`, one file per meeting plus a
//! `folders.json` list. Every write is atomic (temporary file, fsync, rename),
//! and the live meeting is re-saved after each transcript turn, answer or AI
//! topic, so a crash loses at most the last frame. The module is deliberately
//! independent of Tauri and the realtime connection: a later meeting-memory
//! feature can read the same documents with [`MeetingStore`].
//!
//! Every meeting belongs to a folder. A quick (ad-hoc) meeting gets its own
//! hidden auto folder (`auto: true`); a folder meeting belongs to a user
//! folder. "Save as folder" renames the auto folder and flips the flag, so no
//! meeting ever moves between folders. Old stores (a `folders.json` list of
//! names and meetings whose `folder` is an optional name) are migrated
//! idempotently by [`MeetingStore::migrate`] the first time the store is read.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use crate::mapping::MeetingMode;

/// File that lists folders that do not contain a meeting yet.
const FOLDERS_FILE: &str = "folders.json";

/// Prefix of a generated folder id, so a folder reference can be told apart
/// from a legacy folder *name* during migration.
const FOLDER_ID_PREFIX: &str = "f-";

/// One spoken turn in a meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptTurn {
    /// Backend turn id; an empty id is allowed for synthetic lines.
    pub turn_id: String,
    /// The transcribed words.
    pub text: String,
    /// When the turn was recorded (Unix milliseconds).
    pub at: u64,
}

/// One earlier meeting whose notes an answer drew on.
///
/// Written from the `memory.used` frame. An answer with no sources was a
/// general answer (the model's own knowledge).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerSource {
    /// Meeting title, when the server names it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Meeting date, when the server provides one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub date: String,
}

/// One answer the assistant produced during a meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    /// Turn this answer belongs to.
    pub turn_id: String,
    /// Final markdown.
    pub text: String,
    /// Overlay view (`say`, `workflow`, `code`, `qa`, …).
    pub view: String,
    /// When the answer was recorded (Unix milliseconds).
    pub at: u64,
    /// Earlier meetings this answer drew on. Empty for a general answer.
    ///
    /// Optional so old documents (written before meeting memory was surfaced)
    /// still load; the field is omitted again when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<AnswerSource>,
    /// Confidence marker from the realtime frame: `"low"` when the model was
    /// unsure. Optional so old documents still load, and omitted again when the
    /// answer was confident.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
}

/// One confirmed mode change, in server-echo order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeChange {
    /// The mode that became active.
    pub mode: MeetingMode,
    /// When the server confirmed it (Unix milliseconds).
    pub at: u64,
}

/// A folder: either a user folder or a hidden auto folder that belongs to one
/// quick meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    /// Stable id; meetings reference this, never the name.
    #[serde(default)]
    pub id: String,
    /// Human name (unique among user folders).
    #[serde(default)]
    pub name: String,
    /// True for the hidden folder of a quick meeting. "Save as folder" clears
    /// it.
    #[serde(default)]
    pub auto: bool,
    /// UUID of the matching folder in the cloud (C9), once it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_id: Option<String>,
    /// Remember this folder's meetings (memory on/off). It is sent as `memory`
    /// in `meeting.start` and as the cloud folder's `memory_mode`.
    #[serde(default = "default_memory")]
    pub memory: bool,
    /// Creation time (Unix milliseconds).
    #[serde(default)]
    pub created: u64,
}

/// Memory is on unless the file says otherwise (old folders have no flag).
fn default_memory() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A meeting and everything it recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    /// Stable id (also the file name without `.json`).
    pub id: String,
    /// Human title.
    pub title: String,
    /// Folder id. Empty only in a legacy document before migration; new and
    /// migrated meetings always carry one.
    #[serde(default, deserialize_with = "deserialize_folder")]
    pub folder: String,
    /// Creation time (Unix milliseconds).
    pub created: u64,
    /// End time, once the meeting was ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// Transcript turns, oldest first.
    #[serde(default)]
    pub transcript: Vec<TranscriptTurn>,
    /// Answers, oldest first.
    #[serde(default)]
    pub answers: Vec<Answer>,
    /// AI topic titles from `topic` frames, oldest first.
    #[serde(default)]
    pub topics: Vec<String>,
    /// Current live mode, confirmed by the server. Old documents are Assist.
    #[serde(default)]
    pub mode: MeetingMode,
    /// Every confirmed mode change with its timestamp, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mode_changes: Vec<ModeChange>,
    /// The `window.start` view of each turn, so saved answers keep their tab.
    #[serde(default)]
    pub views: BTreeMap<String, String>,
    /// UUID the cloud uses for this meeting. Minted locally for old files so
    /// every meeting has one idempotency key forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_id: Option<String>,
    /// True once `meeting.start` was sent with memory on. A later "save as
    /// folder" then renames the cloud auto folder instead of creating a new
    /// one, so the history stays together.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cloud_started: bool,
}

/// Read a legacy `folder` field (`null`, missing or a name) as a string.
fn deserialize_folder<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let folder = Option::<String>::deserialize(deserializer)?;
    Ok(folder.unwrap_or_default().trim().to_owned())
}

impl Meeting {
    /// A short title for a new meeting: the local date, or "New meeting".
    pub fn default_title(created: u64) -> String {
        let date = civil_date(created);
        if date.is_empty() {
            "New meeting".to_owned()
        } else {
            format!("Meeting {date}")
        }
    }

    /// Apply a confirmed mode and record the change. Returns true when the
    /// mode actually changed (an echo repeating the current mode is a no-op).
    pub fn record_mode(&mut self, mode: MeetingMode, at: u64) -> bool {
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.mode_changes.push(ModeChange { mode, at });
        true
    }
}

/// A meeting as the home list needs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSummary {
    /// Stable id.
    pub id: String,
    /// Human title.
    pub title: String,
    /// Folder id.
    pub folder_id: String,
    /// Folder name (the hidden auto folder's name for a quick meeting).
    pub folder_name: String,
    /// True while the folder is the hidden auto folder of a quick meeting.
    pub folder_auto: bool,
    /// Creation time (Unix milliseconds).
    pub created: u64,
    /// End time, when it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// Number of transcript turns (0 for a meeting that never heard anything).
    pub turns: usize,
    /// Number of answers.
    pub answers: usize,
    /// The most recent AI topic, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
}

/// Everything the home route renders.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingsView {
    /// User folders (auto folders are hidden), sorted by name.
    pub folders: Vec<Folder>,
    /// Meetings, newest first.
    pub meetings: Vec<MeetingSummary>,
}

/// Errors from reading or writing meeting documents.
#[derive(Debug, Error)]
pub enum MeetingError {
    /// A directory or file could not be read.
    #[error("could not read {path}: {source}")]
    Read {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A directory or file could not be written.
    #[error("could not write {path}: {source}")]
    Write {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A meeting document was not valid JSON.
    #[error("could not parse {path}: {source}")]
    Parse {
        /// Path that failed.
        path: PathBuf,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },
    /// The meeting id does not exist.
    #[error("no meeting with id `{0}`")]
    NotFound(String),
    /// The folder id does not exist.
    #[error("no folder with id `{0}`")]
    FolderNotFound(String),
    /// A user folder already uses that name.
    #[error("a folder named `{0}` already exists")]
    FolderExists(String),
}

/// A directory of meeting documents.
#[derive(Debug, Clone)]
pub struct MeetingStore {
    dir: PathBuf,
}

static ID_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static FOLDER_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Current Unix time in milliseconds.
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

/// A stable, filesystem-safe meeting id.
fn meeting_id(now: u64) -> String {
    let sequence = ID_SEQUENCE.fetch_add(1, Ordering::Relaxed) & 0xffff;
    format!("{now:013}-{sequence:04x}")
}

/// A stable folder id (only referenced from documents, never a file name).
fn folder_id(now: u64) -> String {
    let sequence = FOLDER_SEQUENCE.fetch_add(1, Ordering::Relaxed) & 0xffff;
    format!("{FOLDER_ID_PREFIX}{now:013}-{sequence:04x}")
}

/// The default name of the hidden auto folder for a meeting.
fn auto_folder_name(meeting: &Meeting) -> String {
    let title = meeting.title.trim();
    if title.is_empty() {
        Meeting::default_title(meeting.created)
    } else {
        title.to_owned()
    }
}

/// True for ids that can safely name a file inside the store.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

/// True when `id` is a UUID the cloud accepts as a meeting or folder id.
pub fn is_uuid(id: &str) -> bool {
    uuid::Uuid::parse_str(id.trim()).is_ok()
}

/// The cloud id a local meeting starts with: the local id itself when it is
/// already a UUID, otherwise a fresh UUID v4.
pub fn mint_cloud_id(local_id: &str) -> String {
    let local_id = local_id.trim();
    if is_uuid(local_id) {
        local_id.to_ascii_lowercase()
    } else {
        uuid::Uuid::new_v4().to_string()
    }
}

fn civil_date(millis: u64) -> String {
    // A small civil-from-days conversion (Howard Hinnant's algorithm), so the
    // default title needs no date crate.
    let days = (millis / 86_400_000) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

impl MeetingStore {
    /// A store rooted at `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The production store under `data_dir()/meetings`.
    pub fn default_dir() -> Self {
        let dir = foxai_core::paths::data_dir()
            .map(|dir| dir.join("meetings"))
            .unwrap_or_else(|_| PathBuf::from("meetings"));
        Self::new(dir)
    }

    /// The directory holding the documents.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn meeting_path(&self, id: &str) -> Result<PathBuf, MeetingError> {
        if !valid_id(id) {
            return Err(MeetingError::NotFound(id.to_owned()));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    fn folders_path(&self) -> PathBuf {
        self.dir.join(FOLDERS_FILE)
    }

    fn ensure_dir(&self) -> Result<(), MeetingError> {
        fs::create_dir_all(&self.dir).map_err(|source| MeetingError::Write {
            path: self.dir.clone(),
            source,
        })
    }

    /// Create and persist a meeting in `folder` (a folder id), or in a new
    /// hidden auto folder when `folder` is `None` (a quick meeting).
    pub fn create(
        &self,
        title: impl Into<String>,
        folder: Option<String>,
        now: u64,
    ) -> Result<Meeting, MeetingError> {
        match folder.filter(|id| !id.trim().is_empty()) {
            Some(id) => self.create_in_folder(title, id.trim(), now),
            None => self.create_quick(title, now),
        }
    }

    /// Create a quick (ad-hoc) meeting: it always gets its own hidden auto
    /// folder, so every meeting has a folder from the first moment.
    pub fn create_quick(
        &self,
        title: impl Into<String>,
        now: u64,
    ) -> Result<Meeting, MeetingError> {
        self.migrate()?;
        let mut title = title.into().trim().to_owned();
        if title.is_empty() {
            title = Meeting::default_title(now);
        }
        let mut folders = self.read_folders()?;
        let folder = Folder {
            id: folder_id(now),
            name: title.clone(),
            auto: true,
            cloud_id: None,
            memory: true,
            created: now,
        };
        folders.push(folder.clone());
        self.save_folders(&folders)?;
        self.write_meeting(title, folder.id, now)
    }

    /// Create a meeting in an existing folder.
    pub fn create_in_folder(
        &self,
        title: impl Into<String>,
        folder_id: &str,
        now: u64,
    ) -> Result<Meeting, MeetingError> {
        self.migrate()?;
        let folders = self.read_folders()?;
        if !folders.iter().any(|folder| folder.id == folder_id) {
            return Err(MeetingError::FolderNotFound(folder_id.to_owned()));
        }
        let mut title = title.into().trim().to_owned();
        if title.is_empty() {
            title = Meeting::default_title(now);
        }
        self.write_meeting(title, folder_id.to_owned(), now)
    }

    fn write_meeting(
        &self,
        title: String,
        folder: String,
        now: u64,
    ) -> Result<Meeting, MeetingError> {
        let id = meeting_id(now);
        let meeting = Meeting {
            cloud_id: Some(mint_cloud_id(&id)),
            id,
            title,
            folder,
            created: now,
            ended: None,
            transcript: Vec::new(),
            answers: Vec::new(),
            topics: Vec::new(),
            mode: MeetingMode::default(),
            mode_changes: Vec::new(),
            views: BTreeMap::new(),
            cloud_started: false,
        };
        self.save(&meeting)?;
        Ok(meeting)
    }

    /// Atomically write one meeting document.
    pub fn save(&self, meeting: &Meeting) -> Result<(), MeetingError> {
        self.ensure_dir()?;
        let path = self.meeting_path(&meeting.id)?;
        write_json(&path, meeting)
    }

    /// Read one meeting document.
    pub fn load(&self, id: &str) -> Result<Meeting, MeetingError> {
        let path = self.meeting_path(id)?;
        let text = fs::read_to_string(&path).map_err(|source| {
            if source.kind() == io::ErrorKind::NotFound {
                MeetingError::NotFound(id.to_owned())
            } else {
                MeetingError::Read {
                    path: path.clone(),
                    source,
                }
            }
        })?;
        serde_json::from_str(&text).map_err(|source| MeetingError::Parse { path, source })
    }

    /// Delete one meeting document.
    pub fn delete(&self, id: &str) -> Result<(), MeetingError> {
        let path = self.meeting_path(id)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                Err(MeetingError::NotFound(id.to_owned()))
            }
            Err(source) => Err(MeetingError::Read { path, source }),
        }
    }

    /// Rename a meeting.
    pub fn rename(&self, id: &str, title: impl Into<String>) -> Result<Meeting, MeetingError> {
        let mut meeting = self.load(id)?;
        let title = title.into().trim().to_owned();
        if !title.is_empty() {
            meeting.title = title;
        }
        self.save(&meeting)?;
        Ok(meeting)
    }

    /// Move a meeting into a folder (`None` gives it a fresh hidden auto
    /// folder; a meeting is never left without one).
    pub fn move_to_folder(
        &self,
        id: &str,
        folder: Option<String>,
    ) -> Result<Meeting, MeetingError> {
        self.migrate()?;
        let mut meeting = self.load(id)?;
        match folder.filter(|id| !id.trim().is_empty()) {
            Some(folder_id) => {
                let folders = self.read_folders()?;
                if !folders.iter().any(|folder| folder.id == folder_id) {
                    return Err(MeetingError::FolderNotFound(folder_id));
                }
                meeting.folder = folder_id;
            }
            None => {
                let folder = self.new_auto_folder(&meeting)?;
                meeting.folder = folder.id;
            }
        }
        self.save(&meeting)?;
        Ok(meeting)
    }

    /// "Save as folder": rename the meeting's (auto) folder and make it a
    /// normal user folder. Nothing moves; the meeting keeps its folder id.
    pub fn save_as_folder(&self, meeting_id: &str, name: &str) -> Result<Folder, MeetingError> {
        self.migrate()?;
        let now = now_millis();
        let mut meeting = self.load(meeting_id)?;
        let mut folders = self.read_folders()?;
        let desired = name.trim();
        let folder = match folders
            .iter()
            .position(|folder| folder.id == meeting.folder)
        {
            Some(index) => {
                let wanted = if desired.is_empty() {
                    folders[index].name.clone()
                } else {
                    desired.to_owned()
                };
                let unique = unique_folder_name(&folders, &wanted, Some(&meeting.folder));
                folders[index].name = unique;
                folders[index].auto = false;
                folders[index].clone()
            }
            None => {
                // Repair a meeting whose folder disappeared.
                let wanted = if desired.is_empty() {
                    auto_folder_name(&meeting)
                } else {
                    desired.to_owned()
                };
                let id = if meeting.folder.trim().is_empty() {
                    folder_id(now)
                } else {
                    meeting.folder.clone()
                };
                let folder = Folder {
                    id: id.clone(),
                    name: unique_folder_name(&folders, &wanted, None),
                    auto: false,
                    cloud_id: None,
                    memory: true,
                    created: now,
                };
                folders.push(folder.clone());
                meeting.folder = id;
                self.save(&meeting)?;
                folder
            }
        };
        self.save_folders(&folders)?;
        Ok(folder)
    }

    /// Append and persist a hidden auto folder for `meeting`.
    fn new_auto_folder(&self, meeting: &Meeting) -> Result<Folder, MeetingError> {
        let mut folders = self.read_folders()?;
        let folder = Folder {
            id: folder_id(now_millis()),
            name: auto_folder_name(meeting),
            auto: true,
            cloud_id: None,
            memory: true,
            created: meeting.created,
        };
        folders.push(folder.clone());
        self.save_folders(&folders)?;
        Ok(folder)
    }

    /// The folders (including empty ones) and every meeting, newest first.
    /// Auto folders are not part of `folders`; their meetings are still
    /// listed.
    pub fn list(&self) -> Result<MeetingsView, MeetingError> {
        self.migrate()?;
        let folders = self.read_folders()?;
        let mut meetings: Vec<MeetingSummary> = self
            .read_meetings()?
            .into_iter()
            .map(|(_, meeting)| summary(&meeting, &folders))
            .collect();
        meetings.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
        let mut visible: Vec<Folder> = folders.into_iter().filter(|folder| !folder.auto).collect();
        sort_folders(&mut visible);
        Ok(MeetingsView {
            folders: visible,
            meetings,
        })
    }

    /// Every folder, including the hidden auto folders.
    pub fn folders(&self) -> Result<Vec<Folder>, MeetingError> {
        self.migrate()?;
        let mut folders = self.read_folders()?;
        sort_folders(&mut folders);
        Ok(folders)
    }

    /// One folder by id, when it exists.
    pub fn folder(&self, id: &str) -> Result<Option<Folder>, MeetingError> {
        self.migrate()?;
        Ok(self
            .read_folders()?
            .into_iter()
            .find(|folder| folder.id == id))
    }

    /// Create a user folder; an existing name is returned unchanged.
    pub fn create_folder(&self, name: &str) -> Result<Vec<Folder>, MeetingError> {
        self.migrate()?;
        let name = name.trim();
        if name.is_empty() {
            return self.folders();
        }
        let mut folders = self.read_folders()?;
        if !folders
            .iter()
            .any(|folder| !folder.auto && folder.name == name)
        {
            folders.push(Folder {
                id: folder_id(now_millis()),
                name: name.to_owned(),
                auto: false,
                cloud_id: None,
                memory: true,
                created: now_millis(),
            });
            self.save_folders(&folders)?;
        }
        self.folders()
    }

    /// Rename a user folder. Meetings reference the id, so they follow it.
    pub fn rename_folder(&self, id: &str, to: &str) -> Result<Vec<Folder>, MeetingError> {
        self.migrate()?;
        let to = to.trim();
        let mut folders = self.read_folders()?;
        if to.is_empty() {
            return Ok(folders);
        }
        if let Some(index) = folders.iter().position(|folder| folder.id == id) {
            let taken = folders
                .iter()
                .enumerate()
                .any(|(other, folder)| other != index && !folder.auto && folder.name == to);
            if taken {
                return Err(MeetingError::FolderExists(to.to_owned()));
            }
            folders[index].name = to.to_owned();
            self.save_folders(&folders)?;
        }
        Ok(folders)
    }

    /// Delete a folder. Its meetings each get a new hidden auto folder, so a
    /// meeting is never lost or left ungrouped.
    pub fn delete_folder(&self, id: &str) -> Result<Vec<Folder>, MeetingError> {
        self.migrate()?;
        let mut folders = self.read_folders()?;
        if let Some(index) = folders.iter().position(|folder| folder.id == id) {
            folders.remove(index);
            self.save_folders(&folders)?;
            for mut meeting in self.load_all()? {
                if meeting.folder == id {
                    let folder = self.new_auto_folder(&meeting)?;
                    meeting.folder = folder.id;
                    self.save(&meeting)?;
                }
            }
        }
        self.folders()
    }

    /// Bring an old store up to date: convert name-only folders to structs and
    /// give every meeting a folder id. Safe to call repeatedly.
    pub fn migrate(&self) -> Result<(), MeetingError> {
        self.migrate_at(now_millis())
    }

    fn migrate_at(&self, now: u64) -> Result<(), MeetingError> {
        if !self.dir.exists() {
            return Ok(());
        }
        let mut changed = false;
        let mut folders = match self.read_folders_file()? {
            None => Vec::new(),
            Some(FoldersFile::New(mut folders)) => {
                let mut ids = HashSet::new();
                for folder in &mut folders {
                    let id = folder.id.trim().to_owned();
                    if id.is_empty() || !ids.insert(id.clone()) {
                        folder.id = folder_id(now);
                        ids.insert(folder.id.clone());
                        changed = true;
                    } else if folder.id != id {
                        folder.id = id;
                        changed = true;
                    }
                    if folder.name.trim().is_empty() {
                        folder.name = "Folder".to_owned();
                        changed = true;
                    }
                }
                folders
            }
            Some(FoldersFile::Old(names)) => {
                changed = true;
                let mut folders: Vec<Folder> = Vec::new();
                for name in names {
                    let name = name.trim();
                    if name.is_empty() || folders.iter().any(|folder| folder.name == name) {
                        continue;
                    }
                    folders.push(Folder {
                        id: folder_id(now),
                        name: name.to_owned(),
                        auto: false,
                        cloud_id: None,
                        memory: true,
                        created: now,
                    });
                }
                folders
            }
        };

        for (path, mut meeting) in self.read_meetings()? {
            let mut meeting_changed = false;
            let current = meeting.folder.trim().to_owned();
            if current.is_empty() || !folders.iter().any(|folder| folder.id == current) {
                let folder = if current.is_empty() {
                    // A meeting from before folders existed: its own auto folder.
                    let folder = Folder {
                        id: folder_id(now),
                        name: auto_folder_name(&meeting),
                        auto: true,
                        cloud_id: None,
                        memory: true,
                        created: meeting.created,
                    };
                    folders.push(folder.clone());
                    folder
                } else if let Some(existing) = folders
                    .iter()
                    .find(|folder| !folder.auto && folder.name == current)
                    .or_else(|| folders.iter().find(|folder| folder.name == current))
                {
                    // A legacy folder *name*: point the meeting at its folder id.
                    existing.clone()
                } else if current.starts_with(FOLDER_ID_PREFIX) {
                    // A dangling id: keep the meeting in a fresh hidden folder.
                    let folder = Folder {
                        id: folder_id(now),
                        name: auto_folder_name(&meeting),
                        auto: true,
                        cloud_id: None,
                        memory: true,
                        created: meeting.created,
                    };
                    folders.push(folder.clone());
                    folder
                } else {
                    // A legacy name that was never in folders.json.
                    let folder = Folder {
                        id: folder_id(now),
                        name: current.clone(),
                        auto: false,
                        cloud_id: None,
                        memory: true,
                        created: now,
                    };
                    folders.push(folder.clone());
                    folder
                };
                meeting.folder = folder.id;
                meeting_changed = true;
            }
            // Every meeting gets a stable cloud UUID. A local id that is
            // already a UUID is reused, so a second pass changes nothing.
            if meeting.cloud_id.as_deref().is_none_or(|id| !is_uuid(id)) {
                meeting.cloud_id = Some(mint_cloud_id(&meeting.id));
                meeting_changed = true;
            }
            if meeting_changed {
                write_json(&path, &meeting)?;
                changed = true;
            }
        }

        if changed {
            self.save_folders(&folders)?;
        }
        Ok(())
    }

    /// Remember the cloud folder id (C9) for a local folder.
    pub fn set_folder_cloud_id(
        &self,
        id: &str,
        cloud_id: &str,
    ) -> Result<Option<Folder>, MeetingError> {
        self.migrate()?;
        let cloud_id = cloud_id.trim();
        if cloud_id.is_empty() {
            return self.folder(id);
        }
        let mut folders = self.read_folders()?;
        let Some(index) = folders.iter().position(|folder| folder.id == id) else {
            return Ok(None);
        };
        if folders[index].cloud_id.as_deref() != Some(cloud_id) {
            folders[index].cloud_id = Some(cloud_id.to_owned());
            self.save_folders(&folders)?;
        }
        Ok(Some(folders[index].clone()))
    }

    /// Set the per-folder "remember this folder's meetings" switch.
    pub fn set_folder_memory(
        &self,
        id: &str,
        memory: bool,
    ) -> Result<Option<Folder>, MeetingError> {
        self.migrate()?;
        let mut folders = self.read_folders()?;
        let Some(index) = folders.iter().position(|folder| folder.id == id) else {
            return Ok(None);
        };
        if folders[index].memory != memory {
            folders[index].memory = memory;
            self.save_folders(&folders)?;
        }
        Ok(Some(folders[index].clone()))
    }

    /// Remember that a meeting streamed to the cloud (memory on) so a later
    /// "save as folder" renames the existing cloud folder.
    pub fn mark_cloud_started(&self, id: &str) -> Result<Meeting, MeetingError> {
        let mut meeting = self.load(id)?;
        if !meeting.cloud_started {
            meeting.cloud_started = true;
            self.save(&meeting)?;
        }
        Ok(meeting)
    }

    /// Every meeting document, newest first.
    pub fn meetings(&self) -> Result<Vec<Meeting>, MeetingError> {
        self.migrate()?;
        let mut meetings: Vec<Meeting> = self
            .read_meetings()?
            .into_iter()
            .map(|(_, meeting)| meeting)
            .collect();
        meetings.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
        Ok(meetings)
    }

    /// Take over a folder's cloud-owned metadata (name, memory switch, auto
    /// flag) from fox-api without any cloud side effect. Returns true when
    /// something changed.
    ///
    /// The local name keeps its uniqueness invariant: a name another visible
    /// folder already uses is suffixed, so two server folders can never collide
    /// locally.
    pub fn apply_cloud_folder(
        &self,
        id: &str,
        name: &str,
        memory: bool,
        auto: bool,
    ) -> Result<bool, MeetingError> {
        self.migrate()?;
        let mut folders = self.read_folders()?;
        let Some(index) = folders.iter().position(|folder| folder.id == id) else {
            return Ok(false);
        };
        let mut changed = false;
        let name = name.trim();
        if !name.is_empty() {
            let wanted = unique_folder_name(&folders, name, Some(id));
            if folders[index].name != wanted {
                folders[index].name = wanted;
                changed = true;
            }
        }
        if folders[index].memory != memory {
            folders[index].memory = memory;
            changed = true;
        }
        if folders[index].auto != auto {
            folders[index].auto = auto;
            changed = true;
        }
        if changed {
            self.save_folders(&folders)?;
        }
        Ok(changed)
    }

    /// Create the local folder that mirrors a cloud folder (pull); an existing
    /// folder with the same cloud id is returned unchanged.
    pub fn import_folder(
        &self,
        cloud_id: &str,
        name: &str,
        memory: bool,
        auto: bool,
    ) -> Result<Folder, MeetingError> {
        self.migrate()?;
        let cloud_id = cloud_id.trim();
        let mut folders = self.read_folders()?;
        if let Some(folder) = folders
            .iter()
            .find(|folder| folder.cloud_id.as_deref() == Some(cloud_id))
        {
            return Ok(folder.clone());
        }
        let now = now_millis();
        let folder = Folder {
            id: folder_id(now),
            name: unique_folder_name(&folders, name, None),
            auto,
            cloud_id: (!cloud_id.is_empty()).then(|| cloud_id.to_owned()),
            memory,
            created: now,
        };
        folders.push(folder.clone());
        self.save_folders(&folders)?;
        Ok(folder)
    }

    /// Delete a local folder without any cloud side effect: its meetings each
    /// get a new hidden auto folder, exactly like [`Self::delete_folder`]. Used
    /// when the website deleted (or archived) the folder, where queueing a
    /// server delete would be wrong.
    pub fn forget_folder(&self, id: &str) -> Result<Vec<Folder>, MeetingError> {
        self.delete_folder(id)
    }

    fn load_all(&self) -> Result<Vec<Meeting>, MeetingError> {
        Ok(self
            .read_meetings()?
            .into_iter()
            .map(|(_, meeting)| meeting)
            .collect())
    }

    /// The raw `folders.json` contents, in either the old name-list format or
    /// the current struct format.
    fn read_folders_file(&self) -> Result<Option<FoldersFile>, MeetingError> {
        let path = self.folders_path();
        match fs::read_to_string(&path) {
            Ok(text) => {
                if text.trim().is_empty() {
                    return Ok(Some(FoldersFile::New(Vec::new())));
                }
                serde_json::from_str(&text)
                    .map(Some)
                    .map_err(|source| MeetingError::Parse { path, source })
            }
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(MeetingError::Read { path, source }),
        }
    }

    fn read_folders(&self) -> Result<Vec<Folder>, MeetingError> {
        match self.read_folders_file()? {
            None => Ok(Vec::new()),
            Some(FoldersFile::New(folders)) => Ok(folders),
            Some(FoldersFile::Old(names)) => {
                let now = now_millis();
                Ok(names
                    .into_iter()
                    .filter_map(|name| {
                        let name = name.trim();
                        (!name.is_empty()).then(|| Folder {
                            id: folder_id(now),
                            name: name.to_owned(),
                            auto: false,
                            cloud_id: None,
                            memory: true,
                            created: now,
                        })
                    })
                    .collect())
            }
        }
    }

    fn read_meetings(&self) -> Result<Vec<(PathBuf, Meeting)>, MeetingError> {
        let mut meetings = Vec::new();
        if !self.dir.exists() {
            return Ok(meetings);
        }
        let entries = fs::read_dir(&self.dir).map_err(|source| MeetingError::Read {
            path: self.dir.clone(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| MeetingError::Read {
                path: self.dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json")
                || path.file_name().and_then(|name| name.to_str()) == Some(FOLDERS_FILE)
            {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(|source| MeetingError::Read {
                path: path.clone(),
                source,
            })?;
            let meeting: Meeting =
                serde_json::from_str(&text).map_err(|source| MeetingError::Parse {
                    path: path.clone(),
                    source,
                })?;
            meetings.push((path, meeting));
        }
        Ok(meetings)
    }

    fn save_folders(&self, folders: &[Folder]) -> Result<(), MeetingError> {
        self.ensure_dir()?;
        write_json(&self.folders_path(), folders)
    }
}

/// The old (`["Work", …]`) and current (`[{id, name, auto, created}, …]`)
/// `folders.json` formats.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum FoldersFile {
    New(Vec<Folder>),
    Old(Vec<String>),
}

fn sort_folders(folders: &mut [Folder]) {
    folders.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// A user-folder name that does not collide with another visible folder.
fn unique_folder_name(folders: &[Folder], desired: &str, exclude: Option<&str>) -> String {
    let base = desired.trim();
    let base = if base.is_empty() { "Folder" } else { base };
    let taken = |candidate: &str| {
        folders.iter().any(|folder| {
            Some(folder.id.as_str()) != exclude && !folder.auto && folder.name == candidate
        })
    };
    let mut candidate = base.to_owned();
    let mut suffix = 2;
    while taken(&candidate) {
        candidate = format!("{base} {suffix}");
        suffix += 1;
    }
    candidate
}

fn summary(meeting: &Meeting, folders: &[Folder]) -> MeetingSummary {
    let folder = folders.iter().find(|folder| folder.id == meeting.folder);
    MeetingSummary {
        id: meeting.id.clone(),
        title: meeting.title.clone(),
        folder_id: meeting.folder.clone(),
        folder_name: folder
            .map(|folder| folder.name.clone())
            .unwrap_or_else(|| auto_folder_name(meeting)),
        folder_auto: folder.is_none_or(|folder| folder.auto),
        created: meeting.created,
        ended: meeting.ended,
        turns: meeting.transcript.len(),
        answers: meeting.answers.len(),
        topic: meeting.topics.last().cloned(),
    }
}

/// Write `value` to `path` atomically: temp file in the same directory, fsync,
/// then rename over the target.
fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), MeetingError> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| MeetingError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("meeting.json");
    let tmp = path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    };
    if let Err(source) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(MeetingError::Write {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, MeetingStore) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let store = MeetingStore::new(dir.path().join("meetings"));
        (dir, store)
    }

    fn folder_named(folders: Vec<Folder>, name: &str) -> Folder {
        folders
            .into_iter()
            .find(|folder| folder.name == name)
            .unwrap_or_else(|| panic!("no folder named {name}"))
    }

    #[test]
    fn mode_changes_are_recorded_with_timestamps_and_persisted() {
        let (_dir, store) = store();
        let mut meeting = store.create_quick("Interview", 1_000).expect("create");
        assert_eq!(meeting.mode, MeetingMode::Assist);
        assert!(meeting.mode_changes.is_empty());

        assert!(meeting.record_mode(MeetingMode::Notes, 2_000));
        // Repeating the echoed mode is not a second change.
        assert!(!meeting.record_mode(MeetingMode::Notes, 2_500));
        assert!(meeting.record_mode(MeetingMode::Assist, 3_000));
        assert_eq!(meeting.mode, MeetingMode::Assist);
        assert_eq!(
            meeting.mode_changes,
            vec![
                ModeChange {
                    mode: MeetingMode::Notes,
                    at: 2_000
                },
                ModeChange {
                    mode: MeetingMode::Assist,
                    at: 3_000
                },
            ]
        );

        store.save(&meeting).expect("save");
        let reloaded = store.load(&meeting.id).expect("load");
        assert_eq!(reloaded.mode, MeetingMode::Assist);
        assert_eq!(reloaded.mode_changes, meeting.mode_changes);
        let json = serde_json::to_value(&reloaded).expect("json");
        assert_eq!(json["mode"], "assist");
        assert_eq!(json["modeChanges"][0]["mode"], "notes");
        assert_eq!(json["modeChanges"][0]["at"], 2_000);
    }

    #[test]
    fn old_meeting_documents_default_to_assist() {
        let meeting: Meeting = serde_json::from_str(
            r#"{"id":"old","title":"Old","folder":"f-1","created":1,
                "transcript":[],"answers":[],"topics":[],"views":{}}"#,
        )
        .expect("legacy document parses");
        assert_eq!(meeting.mode, MeetingMode::Assist);
        assert!(meeting.mode_changes.is_empty());
    }

    #[test]
    fn a_meeting_round_trips_through_an_atomic_file() {
        let (_dir, store) = store();
        let mut meeting = store
            .create("Design review", None, 1_700_000_000_000)
            .expect("create");
        assert!(store.dir().join(format!("{}.json", meeting.id)).exists());
        assert_eq!(meeting.title, "Design review");
        assert!(!meeting.folder.is_empty(), "a quick meeting has a folder");

        meeting.transcript.push(TranscriptTurn {
            turn_id: "t1".to_owned(),
            text: "Tell me about yourself".to_owned(),
            at: 1_700_000_000_100,
        });
        meeting.topics.push("Introductions".to_owned());
        meeting.answers.push(Answer {
            turn_id: "t2".to_owned(),
            text: "I build systems.".to_owned(),
            view: "say".to_owned(),
            at: 1_700_000_000_200,
            sources: vec![AnswerSource {
                title: "Weekly sync".to_owned(),
                date: "2026-01-02".to_owned(),
            }],
            confidence: Some("low".to_owned()),
        });
        store.save(&meeting).expect("save");

        let loaded = store.load(&meeting.id).expect("load");
        assert_eq!(loaded, meeting);
        // No temporary files survive a successful save.
        let leftovers: Vec<_> = fs::read_dir(store.dir())
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn old_answers_without_sources_load_and_stay_compact() {
        // A document written before answers carried sources.
        let json = r#"{
            "id": "m1",
            "title": "Old meeting",
            "folder": "f-1",
            "created": 1700000000000,
            "answers": [
                {"turnId": "t1", "text": "hi", "view": "say", "at": 1700000000100}
            ]
        }"#;
        let meeting: Meeting = serde_json::from_str(json).expect("old meeting parses");
        assert_eq!(meeting.answers.len(), 1);
        assert!(meeting.answers[0].sources.is_empty());

        // Re-saving keeps the field out, so old files stay byte-stable.
        let written = serde_json::to_value(&meeting).expect("serialize");
        assert!(written["answers"][0].get("sources").is_none());
    }

    #[test]
    fn answer_sources_round_trip_through_json() {
        let answer = Answer {
            turn_id: "t1".to_owned(),
            text: "big answer".to_owned(),
            view: "say".to_owned(),
            at: 1,
            sources: vec![
                AnswerSource {
                    title: "Weekly sync".to_owned(),
                    date: "2026-01-02".to_owned(),
                },
                AnswerSource {
                    title: "Kickoff".to_owned(),
                    date: String::new(),
                },
            ],
            confidence: None,
        };
        let text = serde_json::to_string(&answer).expect("serialize");
        let back: Answer = serde_json::from_str(&text).expect("parse");
        assert_eq!(back, answer);
        // A sourced answer keeps the field.
        assert!(text.contains("\"sources\""));
        // An empty date is omitted, not serialized as an empty string.
        assert!(!text.contains("\"date\":\"\""));
    }

    #[test]
    fn answer_confidence_round_trips_and_stays_compact() {
        let low = Answer {
            turn_id: "t1".to_owned(),
            text: "maybe".to_owned(),
            view: "say".to_owned(),
            at: 1,
            sources: Vec::new(),
            confidence: Some("low".to_owned()),
        };
        let text = serde_json::to_string(&low).expect("serialize");
        assert!(text.contains("\"confidence\":\"low\""));
        let back: Answer = serde_json::from_str(&text).expect("parse");
        assert_eq!(back, low);

        // A confident answer omits the field so old files stay byte-stable.
        let confident = Answer {
            confidence: None,
            ..low
        };
        let text = serde_json::to_string(&confident).expect("serialize");
        assert!(!text.contains("confidence"), "got {text}");

        // A document written before the field existed still loads.
        let json = r#"{
            "id": "m1", "title": "Old", "folder": "f-1", "created": 1700000000000,
            "answers": [{"turnId": "t1", "text": "hi", "view": "say", "at": 1700000000100}]
        }"#;
        let meeting: Meeting = serde_json::from_str(json).expect("old meeting parses");
        assert_eq!(meeting.answers[0].confidence, None);
    }

    #[test]
    fn the_list_is_newest_first_and_carries_counts() {
        let (_dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        let older = store.create("Older", None, 1_000).expect("older");
        let mut newer = store
            .create("Newer", Some(work.id.clone()), 2_000)
            .expect("newer");
        newer.transcript.push(TranscriptTurn {
            turn_id: "t".to_owned(),
            text: "hi".to_owned(),
            at: 2_100,
        });
        newer.topics.push("Topic B".to_owned());
        store.save(&newer).expect("save");

        let view = store.list().expect("list");
        assert_eq!(view.meetings.len(), 2);
        assert_eq!(view.meetings[0].id, newer.id);
        assert_eq!(view.meetings[1].id, older.id);
        assert_eq!(view.meetings[0].turns, 1);
        assert_eq!(view.meetings[0].topic.as_deref(), Some("Topic B"));
        assert_eq!(view.meetings[0].folder_id, work.id);
        assert_eq!(view.meetings[0].folder_name, "Work");
        assert!(!view.meetings[0].folder_auto);
        assert!(view.meetings[1].folder_auto);
    }

    #[test]
    fn deleting_and_renaming_meetings_works() {
        let (_dir, store) = store();
        let meeting = store.create("Old name", None, 1_000).expect("create");
        let renamed = store.rename(&meeting.id, "New name").expect("rename");
        assert_eq!(renamed.title, "New name");
        store.delete(&meeting.id).expect("delete");
        assert!(matches!(
            store.load(&meeting.id),
            Err(MeetingError::NotFound(_))
        ));
        assert!(matches!(
            store.delete(&meeting.id),
            Err(MeetingError::NotFound(_))
        ));
    }

    #[test]
    fn folders_can_be_created_renamed_and_deleted() {
        let (_dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        let meeting = store
            .create_in_folder("In a folder", &work.id, 1_000)
            .expect("create");
        store.create_folder("Personal").expect("create folder");
        let names: Vec<_> = store
            .folders()
            .expect("folders")
            .into_iter()
            .filter(|folder| !folder.auto)
            .map(|folder| folder.name)
            .collect();
        assert_eq!(names, vec!["Personal", "Work"]);

        store.rename_folder(&work.id, "Job").expect("rename folder");
        let moved = store.load(&meeting.id).expect("load");
        assert_eq!(moved.folder, work.id, "meetings follow the folder id");
        let folders = store.folders().expect("folders");
        assert!(folders.iter().any(|folder| folder.name == "Job"));
        assert!(!folders.iter().any(|folder| folder.name == "Work"));
        assert!(matches!(
            store.rename_folder(&work.id, "Personal"),
            Err(MeetingError::FolderExists(_))
        ));

        store.delete_folder(&work.id).expect("delete folder");
        let ungrouped = store.load(&meeting.id).expect("load");
        assert_ne!(ungrouped.folder, work.id);
        assert!(
            !ungrouped.folder.is_empty(),
            "a meeting always has a folder"
        );
        let auto = store
            .folder(&ungrouped.folder)
            .expect("folder")
            .expect("the replacement folder exists");
        assert!(auto.auto);
        let visible: Vec<_> = store
            .list()
            .expect("list")
            .folders
            .into_iter()
            .map(|folder| folder.name)
            .collect();
        assert_eq!(visible, vec!["Personal"], "only the other folder remains");
    }

    #[test]
    fn the_old_folder_format_migrates_idempotently() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("meetings");
        fs::create_dir_all(&path).expect("dir");
        fs::write(path.join(FOLDERS_FILE), r#"["Work","Personal"]"#).expect("old folders");
        // Old documents: a folder name, an explicit null and a missing field.
        fs::write(
            path.join("1000-0000.json"),
            r#"{"id":"1000-0000","title":"Weekly","folder":"Work","created":1000}"#,
        )
        .expect("weekly");
        fs::write(
            path.join("2000-0000.json"),
            r#"{"id":"2000-0000","title":"Interview","folder":null,"created":2000}"#,
        )
        .expect("interview");
        fs::write(
            path.join("3000-0000.json"),
            r#"{"id":"3000-0000","title":"Old","created":3000}"#,
        )
        .expect("old");

        let store = MeetingStore::new(&path);
        let view = store.list().expect("list migrates");
        assert_eq!(
            view.folders
                .iter()
                .map(|folder| folder.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Personal", "Work"]
        );

        let weekly = store.load("1000-0000").expect("weekly");
        assert!(
            view.folders
                .iter()
                .any(|folder| folder.id == weekly.folder && folder.name == "Work"),
            "the legacy name points at the Work folder id"
        );

        let interview = store.load("2000-0000").expect("interview");
        let auto = store
            .folder(&interview.folder)
            .expect("folder")
            .expect("an auto folder was created");
        assert!(auto.auto);
        assert_eq!(auto.name, "Interview");
        let old = store.load("3000-0000").expect("old");
        assert!(!old.folder.is_empty());

        // Idempotent: a second pass changes neither the folders file nor the
        // migrated meeting.
        let folders_before = fs::read_to_string(path.join(FOLDERS_FILE)).expect("folders");
        let weekly_before = fs::read_to_string(path.join("1000-0000.json")).expect("weekly");
        store.migrate().expect("second migration");
        assert_eq!(
            fs::read_to_string(path.join(FOLDERS_FILE)).expect("folders"),
            folders_before
        );
        assert_eq!(
            fs::read_to_string(path.join("1000-0000.json")).expect("weekly"),
            weekly_before
        );
    }

    #[test]
    fn quick_meetings_get_their_own_hidden_auto_folder() {
        let (_dir, store) = store();
        let first = store.create_quick("Interview", 1_000).expect("first");
        let second = store.create_quick("Standup", 2_000).expect("second");
        assert_ne!(first.folder, second.folder);

        let view = store.list().expect("list");
        assert!(view.folders.is_empty(), "auto folders are hidden");
        let auto = store
            .folder(&first.folder)
            .expect("folder")
            .expect("the auto folder exists");
        assert!(auto.auto);
        assert_eq!(auto.name, "Interview");

        assert_eq!(view.meetings[0].folder_id, second.folder);
        assert!(view.meetings[0].folder_auto);
        assert_eq!(view.meetings[0].folder_name, "Standup");
        assert!(view.meetings[1].folder_auto);
    }

    #[test]
    fn save_as_folder_flips_the_flag_without_moving_the_meeting() {
        let (_dir, store) = store();
        let meeting = store.create_quick("Interview", 1_000).expect("meeting");
        let folder = store
            .save_as_folder(&meeting.id, "Interviews")
            .expect("save as folder");
        assert!(!folder.auto);
        assert_eq!(folder.name, "Interviews");
        assert_eq!(folder.id, meeting.folder, "nothing moved");

        let view = store.list().expect("list");
        assert_eq!(view.folders.len(), 1);
        assert_eq!(view.folders[0].name, "Interviews");
        assert!(!view.meetings[0].folder_auto);

        // Saving again is a no-op, and a second auto folder with the same
        // requested name is suffixed instead of merged.
        let again = store
            .save_as_folder(&meeting.id, "Interviews")
            .expect("again");
        assert_eq!(again.id, folder.id);
        assert_eq!(again.name, "Interviews");
        let other = store.create_quick("Second", 2_000).expect("other");
        let other_folder = store
            .save_as_folder(&other.id, "Interviews")
            .expect("second save");
        assert_eq!(other_folder.name, "Interviews 2");
        assert_ne!(other_folder.id, folder.id);
        assert_eq!(store.list().expect("list").folders.len(), 2);
    }

    #[test]
    fn deleting_a_folder_keeps_its_meetings_in_new_auto_folders() {
        let (_dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        let first = store
            .create_in_folder("One", &work.id, 1_000)
            .expect("first");
        let second = store
            .create_in_folder("Two", &work.id, 2_000)
            .expect("second");

        store.delete_folder(&work.id).expect("delete folder");
        let view = store.list().expect("list");
        assert!(view.folders.is_empty());
        assert_eq!(view.meetings.len(), 2);

        for meeting in [&first, &second] {
            let reloaded = store.load(&meeting.id).expect("meeting still exists");
            assert_ne!(reloaded.folder, work.id);
            let folder = store
                .folder(&reloaded.folder)
                .expect("folder")
                .expect("replacement folder");
            assert!(folder.auto);
        }
        let a = store.load(&first.id).expect("first");
        let b = store.load(&second.id).expect("second");
        assert_ne!(a.folder, b.folder, "each meeting gets its own auto folder");
    }

    #[test]
    fn cloud_ids_are_minted_once_and_migrated_idempotently() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("meetings");
        fs::create_dir_all(&path).expect("dir");
        // An old document with no cloud id. Its local id is not a UUID.
        fs::write(
            path.join("1700000000000-0001.json"),
            r#"{"id":"1700000000000-0001","title":"Weekly","folder":null,"created":1}"#,
        )
        .expect("meeting");

        let store = MeetingStore::new(&path);
        store.migrate().expect("migrate old files");
        let migrated = store.load("1700000000000-0001").expect("load");
        let cloud_id = migrated.cloud_id.expect("a cloud id was minted");
        assert!(is_uuid(&cloud_id), "cloud id is a UUID: {cloud_id}");
        assert_eq!(
            store.load("1700000000000-0001").expect("load").cloud_id,
            Some(cloud_id.clone())
        );

        // A meeting created now already has one, and it survives a reload.
        let fresh = store
            .create("New", None, 1_700_000_000_000)
            .expect("create");
        let fresh_cloud = fresh
            .cloud_id
            .clone()
            .expect("new meetings carry a cloud id");
        assert!(is_uuid(&fresh_cloud));
        assert!(!is_uuid(&fresh.id), "the local id stays readable");

        // A second migration changes neither file.
        let before = fs::read_to_string(path.join("1700000000000-0001.json")).expect("read");
        store.migrate().expect("second migration");
        assert_eq!(
            fs::read_to_string(path.join("1700000000000-0001.json")).expect("read"),
            before
        );
        assert_eq!(
            store.load("1700000000000-0001").expect("load").cloud_id,
            Some(cloud_id)
        );

        // A local id that is already a UUID is reused, not duplicated.
        assert_eq!(
            mint_cloud_id("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            "3f2504e0-4f89-41d3-9a0c-0305e82c3301"
        );
    }

    #[test]
    fn folder_memory_defaults_on_and_can_be_switched_off() {
        let (_dir, store) = store();
        let work = folder_named(store.create_folder("Work").expect("folder"), "Work");
        assert!(work.memory, "old and new folders default to memory on");
        assert!(work.cloud_id.is_none());

        let updated = store
            .set_folder_memory(&work.id, false)
            .expect("set memory")
            .expect("folder exists");
        assert!(!updated.memory);
        assert!(
            !store
                .folder(&work.id)
                .expect("folder")
                .expect("exists")
                .memory
        );

        let linked = store
            .set_folder_cloud_id(&work.id, "3f2504e0-4f89-41d3-9a0c-0305e82c3301")
            .expect("set cloud id")
            .expect("folder exists");
        assert_eq!(
            linked.cloud_id.as_deref(),
            Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301")
        );
    }

    #[test]
    fn ids_and_titles_are_safe() {
        let id = meeting_id(1_700_000_000_000);
        assert!(valid_id(&id));
        assert!(!valid_id("../escape"));
        assert!(Meeting::default_title(0).contains("1970"));
    }

    #[test]
    fn invalid_ids_never_escape_the_directory() {
        let (_dir, store) = store();
        assert!(matches!(
            store.load("../config"),
            Err(MeetingError::NotFound(_))
        ));
    }

    #[test]
    fn cloud_folders_can_be_mirrored_without_any_cloud_side_effect() {
        let (_dir, store) = store();
        let imported = store
            .import_folder("3f2504e0-4f89-41d3-9a0c-0305e82c3301", "Work", false, false)
            .expect("import");
        assert_eq!(
            imported.cloud_id.as_deref(),
            Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301")
        );
        assert!(!imported.memory);
        assert!(!imported.auto);
        // Importing the same cloud folder twice reuses the local folder.
        let again = store
            .import_folder("3f2504e0-4f89-41d3-9a0c-0305e82c3301", "Work", false, false)
            .expect("import again");
        assert_eq!(again.id, imported.id);
        assert_eq!(store.folders().expect("folders").len(), 1);

        // A server rename and memory switch are applied in one write.
        assert!(
            store
                .apply_cloud_folder(&imported.id, "Job", true, true)
                .expect("apply")
        );
        let updated = store.folder(&imported.id).expect("folder").expect("exists");
        assert_eq!(updated.name, "Job");
        assert!(updated.memory);
        assert!(updated.auto);
        assert!(
            !store
                .apply_cloud_folder(&imported.id, "Job", true, true)
                .expect("apply"),
            "an unchanged folder is not rewritten"
        );

        // Forgetting it keeps its meetings, each in a new hidden auto folder.
        let meeting = store
            .create_in_folder("Weekly", &imported.id, 1_000)
            .expect("meeting");
        store.forget_folder(&imported.id).expect("forget");
        assert!(store.folder(&imported.id).expect("folder").is_none());
        let moved = store.load(&meeting.id).expect("meeting kept");
        assert!(
            store
                .folder(&moved.folder)
                .expect("folder")
                .expect("replacement")
                .auto
        );
    }

    #[test]
    fn meetings_are_listed_newest_first() {
        let (_dir, store) = store();
        let older = store.create("Older", None, 1_000).expect("older");
        let newer = store.create("Newer", None, 2_000).expect("newer");
        let ids: Vec<String> = store
            .meetings()
            .expect("meetings")
            .into_iter()
            .map(|meeting| meeting.id)
            .collect();
        assert_eq!(ids, vec![newer.id, older.id]);
    }
}
