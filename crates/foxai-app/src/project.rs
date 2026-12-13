//! Per-Series project folder memory.
//!
//! A small JSON file under [`foxai_core::paths::data_dir`] remembers which
//! project folder the user shared for a Series (a folder id). The next call in
//! that Series shares the same folder automatically, as long as it still
//! exists. Only the Series id and the folder path are written; nothing else
//! about the meeting is stored here.
//!
//! The manual override (`project.workspace_dir` in `config.toml`) always wins
//! over this memory; the session decides which one is in effect.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// File name under `data_dir()`.
const FILE_NAME: &str = "project_memory.json";

/// Current on-disk format version.
const VERSION: u32 = 1;

/// Keep the file small; the least recently used Series are dropped first.
const MAX_SERIES: usize = 200;

/// One remembered Series -> folder mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesRecord {
    /// Absolute folder path shared for the Series.
    pub path: String,
    /// When the folder was last shared (Unix milliseconds).
    #[serde(default)]
    pub updated_at: u64,
}

/// The JSON document on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    series: BTreeMap<String, SeriesRecord>,
}

fn default_version() -> u32 {
    VERSION
}

impl Default for MemoryFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            series: BTreeMap::new(),
        }
    }
}

/// The per-Series folder memory, backed by a JSON file.
#[derive(Debug)]
pub struct ProjectMemory {
    path: PathBuf,
    data: Mutex<MemoryFile>,
}

impl ProjectMemory {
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

    /// The folder remembered for `series_id`, if any.
    pub fn get(&self, series_id: &str) -> Option<String> {
        let series_id = series_id.trim();
        if series_id.is_empty() {
            return None;
        }
        let data = self
            .data
            .lock()
            .expect("project memory mutex is not poisoned");
        data.series
            .get(series_id)
            .map(|record| record.path.clone())
            .filter(|path| !path.trim().is_empty())
    }

    /// Remember `path` for `series_id` at `now`.
    pub fn set(&self, series_id: &str, path: &str, now: u64) -> io::Result<()> {
        let series_id = series_id.trim();
        let path = path.trim();
        if series_id.is_empty() || path.is_empty() {
            return Ok(());
        }
        let mut data = self
            .data
            .lock()
            .expect("project memory mutex is not poisoned");
        data.series.insert(
            series_id.to_owned(),
            SeriesRecord {
                path: path.to_owned(),
                updated_at: now,
            },
        );
        trim(&mut data.series);
        write_file(&self.path, &data)
    }

    /// Forget `series_id`.
    pub fn clear(&self, series_id: &str) -> io::Result<()> {
        let series_id = series_id.trim();
        if series_id.is_empty() {
            return Ok(());
        }
        let mut data = self
            .data
            .lock()
            .expect("project memory mutex is not poisoned");
        if data.series.remove(series_id).is_none() {
            return Ok(());
        }
        write_file(&self.path, &data)
    }

    /// The most recently shared folders, newest first, de-duplicated.
    pub fn recent_dirs(&self, limit: usize) -> Vec<PathBuf> {
        let data = self
            .data
            .lock()
            .expect("project memory mutex is not poisoned");
        let mut records: Vec<&SeriesRecord> = data.series.values().collect();
        records.sort_by_key(|record| std::cmp::Reverse(record.updated_at));
        let mut out: Vec<PathBuf> = Vec::new();
        for record in records {
            if out.len() >= limit {
                break;
            }
            let path = PathBuf::from(&record.path);
            if path.as_os_str().is_empty() || out.contains(&path) {
                continue;
            }
            out.push(path);
        }
        out
    }
}

/// Drop the least recently used Series over [`MAX_SERIES`].
fn trim(series: &mut BTreeMap<String, SeriesRecord>) {
    if series.len() <= MAX_SERIES {
        return;
    }
    let mut keys: Vec<(String, u64)> = series
        .iter()
        .map(|(id, record)| (id.clone(), record.updated_at))
        .collect();
    keys.sort_by_key(|(_, updated_at)| *updated_at);
    let excess = series.len() - MAX_SERIES;
    for (id, _) in keys.into_iter().take(excess) {
        series.remove(&id);
    }
}

fn read_file(path: &Path) -> MemoryFile {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(path = %path.display(), error = %error, "ignoring malformed project memory");
            MemoryFile::default()
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => MemoryFile::default(),
        Err(error) => {
            tracing::warn!(path = %path.display(), error = %error, "could not read project memory");
            MemoryFile::default()
        }
    }
}

fn write_file(path: &Path, data: &MemoryFile) -> io::Result<()> {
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

    #[test]
    fn remembering_and_reading_a_series_folder_round_trips() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("project_memory.json");
        let store = ProjectMemory::new(&path);
        store
            .set("f-work", "/Users/me/Code/work", 1_000)
            .expect("set");
        store
            .set("f-home", "/Users/me/Code/home", 2_000)
            .expect("set");

        let reloaded = ProjectMemory::new(&path);
        assert_eq!(
            reloaded.get("f-work").as_deref(),
            Some("/Users/me/Code/work")
        );
        assert_eq!(
            reloaded.get("f-home").as_deref(),
            Some("/Users/me/Code/home")
        );
        assert_eq!(reloaded.get("missing"), None);
        assert_eq!(reloaded.get("  "), None);
    }

    #[test]
    fn setting_the_same_series_updates_in_place() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("project_memory.json");
        let store = ProjectMemory::new(&path);
        store.set("f-work", "/a", 1).expect("set");
        store.set("f-work", "/b", 2).expect("set");
        assert_eq!(store.get("f-work").as_deref(), Some("/b"));
        assert_eq!(store.recent_dirs(10), vec![PathBuf::from("/b")]);
    }

    #[test]
    fn clearing_forgets_the_series() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("project_memory.json");
        let store = ProjectMemory::new(&path);
        store.set("f-work", "/a", 1).expect("set");
        store.clear("f-work").expect("clear");
        assert_eq!(store.get("f-work"), None);
        assert_eq!(ProjectMemory::new(&path).get("f-work"), None);
    }

    #[test]
    fn blank_ids_and_paths_are_ignored() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let store = ProjectMemory::new(dir.path().join("project_memory.json"));
        store.set("", "/a", 1).expect("set");
        store.set("f-work", "  ", 1).expect("set");
        assert_eq!(store.get("f-work"), None);
        assert!(store.recent_dirs(10).is_empty());
    }

    #[test]
    fn recent_dirs_are_newest_first_and_deduplicated() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let store = ProjectMemory::new(dir.path().join("project_memory.json"));
        store.set("f-one", "/a", 100).expect("set");
        store.set("f-two", "/b", 300).expect("set");
        store.set("f-three", "/a", 200).expect("set");
        assert_eq!(
            store.recent_dirs(10),
            vec![PathBuf::from("/b"), PathBuf::from("/a")]
        );
        assert_eq!(store.recent_dirs(1), vec![PathBuf::from("/b")]);
    }

    #[test]
    fn a_malformed_file_starts_empty_instead_of_failing() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("project_memory.json");
        fs::write(&path, "{not json").expect("write");
        let store = ProjectMemory::new(&path);
        assert_eq!(store.get("f-work"), None);
        store
            .set("f-work", "/a", 1)
            .expect("a later set repairs it");
        assert_eq!(
            ProjectMemory::new(&path).get("f-work").as_deref(),
            Some("/a")
        );
    }

    #[test]
    fn the_series_count_is_capped() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("project_memory.json");
        let store = ProjectMemory::new(&path);
        for index in 0..(MAX_SERIES + 5) {
            store
                .set(&format!("f-{index}"), &format!("/p/{index}"), index as u64)
                .expect("set");
        }
        let data = read_file(&path);
        assert_eq!(data.series.len(), MAX_SERIES);
        // The oldest were dropped.
        assert!(!data.series.contains_key("f-0"));
        assert!(data.series.contains_key(&format!("f-{}", MAX_SERIES + 4)));
    }
}
