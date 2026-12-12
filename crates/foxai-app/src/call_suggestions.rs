//! Learned folder suggestions for detected calls.
//!
//! A small JSON file under [`foxai_core::paths::data_dir`] remembers which
//! folder the user last started a meeting in for a detected meeting app. The
//! key is the app name plus an opaque hash of a short window-title keyword, so
//! a recurring call ("Weekly sync") can be told apart from another call in the
//! same app without ever storing the window title. Only the app name, the
//! keyword hash, the folder id and a timestamp are written: folder names,
//! window titles and account data never are.
//!
//! Suggestions are read-only: the module never starts a meeting. The call
//! prompt offers the folder and the user still has to pick it.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// File name under `data_dir()`.
const FILE_NAME: &str = "call_suggestions.json";

/// Current on-disk format version.
const VERSION: u32 = 1;

/// Keep the file small; the oldest records are dropped first.
const MAX_RECORDS: usize = 200;

/// A title token that says nothing about the meeting, so it is not learned.
const GENERIC_WORDS: &[&str] = &[
    "zoom",
    "google",
    "meet",
    "teams",
    "microsoft",
    "webex",
    "facetime",
    "slack",
    "discord",
    "whereby",
    "jitsi",
    "huddle",
    "call",
    "meeting",
    "webinar",
    "video",
    "conference",
    "join",
    "app",
    "com",
    "www",
    "us",
    "wc",
];

/// One learned "this app + title keyword used this folder" fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionRecord {
    /// Detected meeting app, for example `Zoom`.
    pub app: String,
    /// Opaque hash of the normalised window-title keyword, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_hash: Option<String>,
    /// Local folder id the meeting was started in.
    pub folder_id: String,
    /// When the folder was last used (Unix milliseconds).
    pub updated_at: u64,
}

/// The JSON document on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuggestionFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    records: Vec<SuggestionRecord>,
}

fn default_version() -> u32 {
    VERSION
}

impl Default for SuggestionFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            records: Vec::new(),
        }
    }
}

/// A short, normalised keyword from a window title, or `None` when the title
/// only contains the app or other generic words.
///
/// The actual title never leaves this function; callers store only its hash.
pub fn title_keyword(title: &str) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for raw in title.split(|ch: char| !ch.is_alphanumeric()) {
        let word = raw.trim().to_lowercase();
        if word.len() < 2 || GENERIC_WORDS.contains(&word.as_str()) || words.contains(&word) {
            continue;
        }
        words.push(word);
        if words.len() == 4 {
            break;
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// A stable, non-reversible (for practical purposes) 64-bit FNV-1a hash.
fn keyword_hash(keyword: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in keyword.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The stored title hash for `title`, when the title has a useful keyword.
fn title_hash(title: &str) -> Option<String> {
    title_keyword(title).as_deref().map(keyword_hash)
}

/// The most recent matching record.
fn newest(
    records: &[SuggestionRecord],
    keep: impl Fn(&SuggestionRecord) -> bool,
) -> Option<&SuggestionRecord> {
    records
        .iter()
        .filter(|record| !record.folder_id.trim().is_empty() && keep(record))
        .max_by_key(|record| record.updated_at)
}

/// Pick the folder to suggest: an exact app + title-keyword match first, then
/// the app's most recent folder, then the most recently used folder overall.
pub fn suggest(records: &[SuggestionRecord], app: &str, title: &str) -> Option<String> {
    let app = app.trim();
    if app.is_empty() {
        return None;
    }
    if let Some(hash) = title_hash(title)
        && let Some(record) = newest(records, |record| {
            record.app.eq_ignore_ascii_case(app)
                && record.title_hash.as_deref() == Some(hash.as_str())
        })
    {
        return Some(record.folder_id.clone());
    }
    if let Some(record) = newest(records, |record| record.app.eq_ignore_ascii_case(app)) {
        return Some(record.folder_id.clone());
    }
    newest(records, |_| true).map(|record| record.folder_id.clone())
}

/// Remember that `app` (with `title`) used `folder_id` at `now`.
pub fn remember(
    records: &mut Vec<SuggestionRecord>,
    app: &str,
    title: &str,
    folder_id: &str,
    now: u64,
) {
    let app = app.trim();
    let folder_id = folder_id.trim();
    if app.is_empty() || folder_id.is_empty() {
        return;
    }
    let hash = title_hash(title);
    if let Some(record) = records
        .iter_mut()
        .find(|record| record.app.eq_ignore_ascii_case(app) && record.title_hash == hash)
    {
        record.app = app.to_owned();
        record.folder_id = folder_id.to_owned();
        record.updated_at = now;
        return;
    }
    records.push(SuggestionRecord {
        app: app.to_owned(),
        title_hash: hash,
        folder_id: folder_id.to_owned(),
        updated_at: now,
    });
    if records.len() > MAX_RECORDS {
        records.sort_by_key(|record| record.updated_at);
        let excess = records.len() - MAX_RECORDS;
        records.drain(0..excess);
    }
}

/// The learned suggestions, backed by a JSON file.
#[derive(Debug)]
pub struct CallSuggestions {
    path: PathBuf,
    data: Mutex<SuggestionFile>,
}

impl CallSuggestions {
    /// The production file under `data_dir()`.
    pub fn default_path() -> PathBuf {
        foxai_core::paths::data_dir()
            .map(|dir| dir.join(FILE_NAME))
            .unwrap_or_else(|_| PathBuf::from(FILE_NAME))
    }

    /// Load the file at `path`; a missing or malformed file starts empty.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = read_file(&path);
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The folder id to suggest for `app` and `title`, if one was learned.
    pub fn suggest(&self, app: &str, title: &str) -> Option<String> {
        let data = self
            .data
            .lock()
            .expect("call suggestions mutex is not poisoned");
        suggest(&data.records, app, title)
    }

    /// Learn that a meeting in `folder_id` was started for `app`.
    pub fn record(&self, app: &str, title: &str, folder_id: &str, now: u64) -> io::Result<()> {
        let mut data = self
            .data
            .lock()
            .expect("call suggestions mutex is not poisoned");
        remember(&mut data.records, app, title, folder_id, now);
        write_file(&self.path, &data)
    }
}

fn read_file(path: &Path) -> SuggestionFile {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(path = %path.display(), error = %error, "ignoring malformed call suggestions");
            SuggestionFile::default()
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => SuggestionFile::default(),
        Err(error) => {
            tracing::warn!(path = %path.display(), error = %error, "could not read call suggestions");
            SuggestionFile::default()
        }
    }
}

fn write_file(path: &Path, data: &SuggestionFile) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(data)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(FILE_NAME);
    let tmp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let write = || -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    };
    if let Err(error) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(app: &str, title: &str, folder: &str, at: u64) -> SuggestionRecord {
        SuggestionRecord {
            app: app.to_owned(),
            title_hash: title_hash(title),
            folder_id: folder.to_owned(),
            updated_at: at,
        }
    }

    #[test]
    fn an_exact_app_and_keyword_match_wins_then_the_app_then_the_newest() {
        let records = vec![
            record("Zoom", "", "f-old", 100),
            record("Zoom", "Weekly sync", "f-sync", 200),
            record("Microsoft Teams", "Design review", "f-design", 300),
        ];

        // The same app and title keyword prefers its own folder.
        assert_eq!(
            suggest(&records, "Zoom", "Weekly sync - Zoom Meeting"),
            Some("f-sync".to_owned())
        );
        // The same app with a different title falls back to its newest folder.
        assert_eq!(
            suggest(&records, "Zoom", "Something else"),
            Some("f-sync".to_owned())
        );
        // An unknown app gets the most recently used folder overall.
        assert_eq!(
            suggest(&records, "Webex", "Anything"),
            Some("f-design".to_owned())
        );
        // No records at all: only New meeting can be offered.
        assert_eq!(suggest(&[], "Zoom", "Weekly sync"), None);
    }

    #[test]
    fn remembering_updates_the_same_app_and_keyword_in_place() {
        let mut records = Vec::new();
        remember(&mut records, "Zoom", "Weekly sync", "f-one", 100);
        remember(&mut records, "Zoom", "Weekly sync", "f-two", 200);
        assert_eq!(records.len(), 1, "the same key is updated, not duplicated");
        assert_eq!(records[0].folder_id, "f-two");
        assert_eq!(records[0].updated_at, 200);

        // A different keyword or app is a separate fact.
        remember(&mut records, "Zoom", "1:1 with Sam", "f-one", 300);
        remember(&mut records, "Webex", "", "f-three", 400);
        assert_eq!(records.len(), 3);
        assert_eq!(
            suggest(&records, "Zoom", "Weekly sync"),
            Some("f-two".to_owned())
        );
    }

    #[test]
    fn blank_apps_and_folders_are_never_learned() {
        let mut records = Vec::new();
        remember(&mut records, "", "Weekly sync", "f-one", 100);
        remember(&mut records, "Zoom", "Weekly sync", "  ", 100);
        assert!(records.is_empty());
        assert_eq!(suggest(&records, "", "Weekly sync"), None);
    }

    #[test]
    fn only_an_opaque_title_hash_is_written() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("call_suggestions.json");
        let store = CallSuggestions::new(&path);
        store
            .record("Zoom", "Weekly sync - Zoom Meeting", "f-work", 1_000)
            .expect("record");
        store.record("Zoom", "", "f-quick", 2_000).expect("record");

        let text = fs::read_to_string(&path).expect("read");
        assert!(!text.contains("Weekly"), "window titles are not stored");
        assert!(!text.contains("sync"), "the keyword is hashed");
        assert!(text.contains("Zoom"));
        assert!(text.contains("f-work"));

        // The file round-trips and still matches the same keyword.
        let reloaded = CallSuggestions::new(&path);
        assert_eq!(
            reloaded.suggest("Zoom", "Weekly sync - Zoom Meeting"),
            Some("f-work".to_owned())
        );
        assert_eq!(
            reloaded.suggest("Zoom", "Anything else"),
            Some("f-quick".to_owned())
        );
    }

    #[test]
    fn a_malformed_file_starts_empty_instead_of_failing() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("call_suggestions.json");
        fs::write(&path, "{not json").expect("write");
        let store = CallSuggestions::new(&path);
        assert_eq!(store.suggest("Zoom", "Weekly sync"), None);
        store
            .record("Zoom", "Weekly sync", "f-work", 1_000)
            .expect("a later record repairs the file");
        assert_eq!(
            CallSuggestions::new(&path).suggest("Zoom", "Weekly sync"),
            Some("f-work".to_owned())
        );
    }

    #[test]
    fn title_keywords_skip_the_app_and_keep_at_most_four_words() {
        assert_eq!(title_keyword("Zoom Meeting"), None);
        assert_eq!(
            title_keyword("Google Meet – Standup"),
            Some("standup".to_owned())
        );
        assert_eq!(
            title_keyword("Weekly design review with the platform team"),
            Some("weekly design review with".to_owned())
        );
        assert_eq!(title_keyword(""), None);
    }
}
