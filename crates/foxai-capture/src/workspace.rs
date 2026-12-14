//! Workspace scanner for `workspace.sync` (C3).
//!
//! Scans the user's chosen folder with the same rules as the backend's
//! `workspace.py` (`SOURCE_EXTENSIONS`, `SOURCE_NAMES`, `SKIP_DIRS`,
//! `MAX_FILE_BYTES` 200 KiB, `MAX_FILES` 400, `MAX_TOTAL_BYTES` 3 MiB), keeps
//! POSIX relative paths for UTF-8 source files, and reports a delta between
//! scans.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ignore::WalkBuilder;
use thiserror::Error;

/// File extensions that are considered source files.
pub const SOURCE_EXTENSIONS: &[&str] = &[
    "py", "js", "jsx", "ts", "tsx", "go", "java", "kt", "rs", "rb", "php", "cs", "c", "cc", "cpp",
    "h", "hpp", "swift", "sql", "json", "yaml", "yml", "toml", "md", "html", "css", "sh",
];

/// Exact file names that are considered source files.
pub const SOURCE_NAMES: &[&str] = &[".env.example"];

/// Directory names that are never scanned.
pub const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "env",
    "__pycache__",
    "dist",
    "build",
    ".next",
    ".nuxt",
    "target",
    ".idea",
    ".vscode",
    "coverage",
    ".pytest_cache",
    ".mypy_cache",
];

/// Directory names that are never scanned because they hold secrets, whatever
/// the extension rules would otherwise allow.
pub const SECRET_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".docker", ".kube"];

/// Largest single file that is shared (200 KiB).
pub const MAX_FILE_BYTES: u64 = 200 * 1024;
/// Largest number of files that are shared.
pub const MAX_FILES: usize = 400;
/// Largest total size of all shared files (3 MiB).
pub const MAX_TOTAL_BYTES: usize = 3 * 1024 * 1024;

/// One file in a [`WorkspaceDelta`].
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceFile {
    /// POSIX relative path from the workspace root.
    pub path: String,
    /// UTF-8 file contents.
    pub text: String,
    /// Modification time, seconds since the Unix epoch (with fractions).
    pub mtime: f64,
}

/// The change set produced by one scan.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkspaceDelta {
    /// `true` replaces the whole workspace; `false` applies `upsert`/`delete`.
    pub full: bool,
    /// New or changed files.
    pub upsert: Vec<WorkspaceFile>,
    /// Paths removed since the previous scan.
    pub delete: Vec<String>,
}

/// Errors from scanning the workspace.
#[derive(Debug, Error)]
pub enum ScanError {
    /// The workspace root could not be read.
    #[error("the workspace folder {path} could not be read: {source}")]
    Root {
        /// The root that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The workspace root is not a directory.
    #[error("the workspace folder {0} is not a directory")]
    NotDirectory(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stamp {
    mtime: f64,
    size: u64,
}

/// Scans a workspace folder, remembering what the previous scan saw.
#[derive(Debug, Clone)]
pub struct WorkspaceScanner {
    root: PathBuf,
    seen: BTreeMap<String, Stamp>,
    first: bool,
}

impl WorkspaceScanner {
    /// Create a scanner for `root`. The first [`Self::scan`] is `full`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            seen: BTreeMap::new(),
            first: true,
        }
    }

    /// The scanned folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// How many files the previous scan kept (the status-bar chip's count).
    pub fn file_count(&self) -> usize {
        self.seen.len()
    }

    /// The relative paths of the files the last scan kept, sorted.
    ///
    /// The project tree renders these; it is the same list `workspace.sync`
    /// sent, so the tree never rescans the folder on its own.
    pub fn paths(&self) -> Vec<String> {
        self.seen.keys().cloned().collect()
    }

    /// Scan the folder and return the change set since the previous scan.
    pub fn scan(&mut self) -> Result<WorkspaceDelta, ScanError> {
        let metadata = fs::metadata(&self.root).map_err(|source| ScanError::Root {
            path: self.root.clone(),
            source,
        })?;
        if !metadata.is_dir() {
            return Err(ScanError::NotDirectory(self.root.clone()));
        }
        // Validate readability of the root explicitly so a permission problem
        // is not silently reported as an empty workspace.
        fs::read_dir(&self.root).map_err(|source| ScanError::Root {
            path: self.root.clone(),
            source,
        })?;

        let selected = self.collect();

        let mut upsert = Vec::new();
        for (path, absolute, stamp) in &selected {
            let changed = self.seen.get(path) != Some(stamp);
            if (self.first || changed)
                && let Some(text) = read_utf8(absolute)
            {
                upsert.push(WorkspaceFile {
                    path: path.clone(),
                    text,
                    mtime: stamp.mtime,
                });
            }
        }

        let present: std::collections::BTreeSet<&String> = selected.iter().map(|s| &s.0).collect();
        let delete: Vec<String> = self
            .seen
            .keys()
            .filter(|key| !present.contains(key))
            .cloned()
            .collect();

        let full = self.first;
        self.seen = selected
            .into_iter()
            .map(|(path, _, stamp)| (path, stamp))
            .collect();
        self.first = false;

        Ok(WorkspaceDelta {
            full,
            upsert,
            delete,
        })
    }

    /// Walk the tree and apply the ignore and secret rules, then the file
    /// count / total size limits.
    ///
    /// The walk uses the [`ignore`] crate, so `.gitignore` files at the root
    /// and in nested folders are respected (with the standard negation rules),
    /// and never descends into [`SKIP_DIRS`] / [`SECRET_DIRS`]. Hidden files are
    /// still visited so `.env.example` can be shared.
    fn collect(&self) -> Vec<(String, PathBuf, Stamp)> {
        let mut candidates: Vec<(String, PathBuf, Stamp)> = Vec::new();

        let walker = WalkBuilder::new(&self.root)
            .hidden(false)
            .parents(false)
            .ignore(false)
            .git_ignore(true)
            .git_global(false)
            .git_exclude(false)
            .require_git(false)
            .follow_links(false)
            .filter_entry(|entry| {
                if entry.depth() == 0 || !entry.file_type().is_some_and(|kind| kind.is_dir()) {
                    return true;
                }
                let name = entry.file_name().to_string_lossy();
                !SKIP_DIRS.contains(&name.as_ref()) && !SECRET_DIRS.contains(&name.as_ref())
            })
            .build();

        for entry in walker {
            let Ok(entry) = entry else {
                continue;
            };
            if entry.depth() == 0 {
                continue;
            }
            let Some(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let path = entry.path();
            if !is_source(path)
                || is_secret_file(&path.file_name().unwrap_or_default().to_string_lossy())
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.len() > MAX_FILE_BYTES {
                continue;
            }
            candidates.push((
                relative_posix(&self.root, path),
                path.to_path_buf(),
                Stamp {
                    mtime: mtime_seconds(&metadata),
                    size: metadata.len(),
                },
            ));
        }

        candidates.sort_by(|left, right| left.0.cmp(&right.0));

        let mut selected = Vec::new();
        let mut total: usize = 0;
        for candidate in candidates {
            if selected.len() >= MAX_FILES {
                break;
            }
            if total + candidate.2.size as usize > MAX_TOTAL_BYTES {
                break;
            }
            total += candidate.2.size as usize;
            selected.push(candidate);
        }
        selected
    }
}

/// True when a file name must never be shared, whatever its extension.
///
/// Secrets are skipped even when a `.gitignore` does not mention them, so a
/// manually chosen folder cannot leak credentials. `.env.example` and
/// `.env.sample` are templates, not secrets, and stay shareable.
pub fn is_secret_file(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower == ".env.example" || lower == ".env.sample" {
        return false;
    }
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if matches!(lower.as_str(), ".npmrc" | ".pypirc" | ".netrc") {
        return true;
    }
    if lower.starts_with("credentials") || lower.starts_with("secrets") {
        return true;
    }
    if lower.starts_with("id_rsa") || lower.starts_with("id_ed25519") {
        return true;
    }
    let extension = Path::new(&lower)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    matches!(extension, "pem" | "key" | "p12" | "pfx" | "keystore")
}

fn is_source(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|name| name.to_str())
        && SOURCE_NAMES.contains(&name)
    {
        return true;
    }
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) => SOURCE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension)),
        None => false,
    }
}

fn relative_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn mtime_seconds(metadata: &fs::Metadata) -> f64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

fn read_utf8(path: &Path) -> Option<String> {
    String::from_utf8(fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tempfile::TempDir;

    use super::*;

    fn write(root: &Path, relative: &str, contents: &[u8]) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        let mut file = fs::File::create(path).expect("create file");
        file.write_all(contents).expect("write file");
    }

    #[test]
    fn first_scan_is_full() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "src/app.py", b"print('hi')\n");
        write(temp.path(), "README.md", b"# hi\n");
        write(temp.path(), "logo.png", b"not source");

        let mut scanner = WorkspaceScanner::new(temp.path());
        let delta = scanner.scan().expect("scan");
        assert!(delta.full);
        assert!(delta.delete.is_empty());
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["README.md", "src/app.py"]);
        let app = delta
            .upsert
            .iter()
            .find(|f| f.path == "src/app.py")
            .expect("app.py");
        assert_eq!(app.text, "print('hi')\n");
        assert!(app.mtime > 0.0);
    }

    #[test]
    fn second_scan_reports_only_changes() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "a.py", b"one");
        write(temp.path(), "b.py", b"two");

        let mut scanner = WorkspaceScanner::new(temp.path());
        assert!(scanner.scan().expect("first").full);

        write(temp.path(), "a.py", b"one changed");
        write(temp.path(), "c.py", b"three");
        fs::remove_file(temp.path().join("b.py")).expect("remove");

        let delta = scanner.scan().expect("second");
        assert!(!delta.full);
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["a.py", "c.py"]);
        assert_eq!(delta.delete, vec!["b.py".to_owned()]);
    }

    #[test]
    fn unchanged_files_after_the_first_scan_are_not_reported() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "a.py", b"one");
        let mut scanner = WorkspaceScanner::new(temp.path());
        scanner.scan().expect("first");
        let delta = scanner.scan().expect("second");
        assert!(!delta.full);
        assert!(delta.upsert.is_empty());
        assert!(delta.delete.is_empty());
    }

    #[test]
    fn skip_dirs_and_non_source_files_are_ignored() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "keep.rs", b"fn main() {}");
        write(temp.path(), "node_modules/dep/index.js", b"x");
        write(temp.path(), ".git/config", b"x");
        write(temp.path(), "target/debug/out.json", b"x");
        write(temp.path(), "image.png", b"x");
        write(temp.path(), ".env.example", b"FOO=bar");

        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec![".env.example", "keep.rs"]);
    }

    #[test]
    fn secret_files_are_never_shared() {
        for name in [
            ".env",
            ".env.local",
            ".env.production",
            "server.pem",
            "private.key",
            "cert.p12",
            "bundle.pfx",
            "release.keystore",
            "id_rsa",
            "id_rsa.pub",
            "id_ed25519",
            "credentials",
            "credentials.json",
            "secrets.toml",
            ".npmrc",
            ".pypirc",
            ".netrc",
        ] {
            assert!(is_secret_file(name), "{name} must be treated as a secret");
        }
        // Templates and ordinary files are not secrets.
        for name in [
            ".env.example",
            ".env.sample",
            "keyboard.rs",
            "main.py",
            "README.md",
        ] {
            assert!(!is_secret_file(name), "{name} must not be a secret");
        }
        // The rule is case-insensitive.
        assert!(is_secret_file(".ENV"));
        assert!(is_secret_file("SERVER.PEM"));
    }

    #[test]
    fn secret_files_and_dirs_are_skipped_by_a_scan() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "app.py", b"ok");
        write(temp.path(), ".env", b"SECRET=1");
        write(temp.path(), ".env.local", b"SECRET=2");
        write(temp.path(), "deploy.pem", b"-----BEGIN");
        write(temp.path(), "id_rsa", b"key");
        write(temp.path(), ".ssh/config", b"host");
        write(temp.path(), ".aws/credentials", b"aws");
        write(temp.path(), ".env.example", b"TEMPLATE=1");

        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec![".env.example", "app.py"]);
    }

    #[test]
    fn root_gitignore_is_respected() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), ".gitignore", b"ignored.py\nbuild_dir/\n");
        write(temp.path(), "kept.py", b"ok");
        write(temp.path(), "ignored.py", b"nope");
        write(temp.path(), "build_dir/inside.py", b"nope");

        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["kept.py"]);
    }

    #[test]
    fn nested_gitignore_and_negation_are_respected() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "app.py", b"ok");
        write(temp.path(), "pkg/.gitignore", b"*.py\n!keep.py\n");
        write(temp.path(), "pkg/drop.py", b"nope");
        write(temp.path(), "pkg/keep.py", b"kept");

        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["app.py", "pkg/keep.py"]);
    }

    #[test]
    fn gitignored_files_never_surface_or_reappear() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), ".gitignore", b"secret.py\n");
        write(temp.path(), "app.py", b"ok");

        let mut scanner = WorkspaceScanner::new(temp.path());
        let first = scanner.scan().expect("first");
        assert_eq!(
            first
                .upsert
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            vec!["app.py"]
        );

        // A file added later that the .gitignore matches is never shared.
        write(temp.path(), "secret.py", b"nope");
        let second = scanner.scan().expect("second");
        assert!(second.upsert.is_empty());
        assert!(second.delete.is_empty());
    }

    #[test]
    fn the_file_count_tracks_the_last_scan() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "a.py", b"1");
        write(temp.path(), "b.py", b"2");
        let mut scanner = WorkspaceScanner::new(temp.path());
        assert_eq!(scanner.file_count(), 0);
        scanner.scan().expect("scan");
        assert_eq!(scanner.file_count(), 2);
    }

    #[test]
    fn the_file_list_is_the_last_scan() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "b.py", b"2");
        write(temp.path(), "src/a.py", b"1");
        let mut scanner = WorkspaceScanner::new(temp.path());
        assert!(scanner.paths().is_empty());
        scanner.scan().expect("scan");
        assert_eq!(scanner.paths(), vec!["b.py", "src/a.py"]);
    }

    #[test]
    fn non_utf8_files_are_skipped() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "good.py", b"ok");
        write(temp.path(), "bad.py", &[0xff, 0xfe, 0x00, 0x01]);

        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["good.py"]);
    }

    #[test]
    fn files_over_the_size_limit_are_skipped() {
        let temp = TempDir::new().expect("tempdir");
        write(temp.path(), "small.py", b"ok");
        let big = vec![b'a'; (MAX_FILE_BYTES + 1) as usize];
        write(temp.path(), "big.py", &big);

        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        let paths: Vec<&str> = delta.upsert.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["small.py"]);
    }

    #[test]
    fn the_file_count_is_capped() {
        let temp = TempDir::new().expect("tempdir");
        for index in 0..(MAX_FILES + 5) {
            write(temp.path(), &format!("f{index:04}.py"), b"x");
        }
        let delta = WorkspaceScanner::new(temp.path()).scan().expect("scan");
        assert_eq!(delta.upsert.len(), MAX_FILES);
    }

    #[test]
    fn missing_root_is_an_error() {
        let temp = TempDir::new().expect("tempdir");
        let missing = temp.path().join("nope");
        let error = WorkspaceScanner::new(&missing).scan().expect_err("fail");
        assert!(matches!(error, ScanError::Root { .. }));
    }
}
