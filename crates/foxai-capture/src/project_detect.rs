//! Cheap, time-limited project detection for the "share this folder" prompt.
//!
//! The detector looks at the frontmost window and, when it belongs to a known
//! editor or terminal, works out which project folder is open:
//!
//! - **Editor** ([`CandidateSource::Editor`]): VS Code, Cursor, Windsurf, Zed,
//!   a JetBrains IDE or Xcode. The project name is parsed from the window title
//!   and resolved against the editor's recent-workspace state when that state
//!   is plain JSON/XML ([`parse_vscode_storage`],
//!   [`parse_jetbrains_recent_projects`]) or against a few common code roots.
//! - **Terminal** ([`CandidateSource::Terminal`]): Terminal, iTerm2, Warp,
//!   Ghostty and friends. The cwd of the most recently started foreground shell
//!   child process is used.
//! - **Recent repo** ([`CandidateSource::RecentRepo`]): the folders the app has
//!   shared before, passed in by the caller.
//!
//! Every candidate is normalised to its git root (when it is inside a repo) and
//! must be a directory inside the user's home that is not the home directory or
//! a system/Library path. The whole probe is bounded by a budget (500 ms by
//! default) so it never stalls audio.
//!
//! Reading window titles needs Screen Recording on macOS. When it is not
//! granted the titles come back empty, no editor project can be named, and the
//! detector simply returns fewer candidates — it never fails.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The default probe budget.
pub const DEFAULT_BUDGET: Duration = Duration::from_millis(500);

/// Where a [`ProjectCandidate`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateSource {
    /// The frontmost window is a known editor with an open folder.
    Editor,
    /// The frontmost window is a terminal; its shell's cwd.
    Terminal,
    /// A folder the app shared before (config or per-Series memory).
    RecentRepo,
}

impl CandidateSource {
    /// Ranking weight; lower is offered first.
    fn rank(self) -> u8 {
        match self {
            Self::Editor => 0,
            Self::Terminal => 1,
            Self::RecentRepo => 2,
        }
    }
}

/// One folder the detector thinks the user is working in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCandidate {
    /// Absolute, normalised folder path.
    pub path: PathBuf,
    /// Where the candidate came from.
    pub source: CandidateSource,
    /// Human name of the app that produced it (for the prompt).
    pub app_name: String,
}

/// One editor window, reduced to what the detector needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FrontWindow {
    app: String,
    title: String,
    pid: u32,
}

/// What the frontmost editor window says about the project (C14 §1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditorWindow {
    /// Owner name of the app, for example `Cursor`.
    pub app: String,
    /// Project folder name from the title, before it is resolved to a path.
    pub folder: Option<String>,
    /// Source file the editor shows, when the title names one.
    pub file: Option<String>,
    /// Caret line the title names (`file.py:58:12`), when present.
    pub line: Option<u32>,
}

/// The editor window facts of the frontmost window, or `None`.
///
/// Only the window title is read (no screen capture), so this is safe to call
/// every few seconds during a meeting.
pub fn observe_editor() -> Option<EditorWindow> {
    let front = frontmost_window()?;
    let mut window = parse_editor_title(&front.app, &front.title)?;
    window.app = front.app;
    Some(window)
}

/// The owner name of the frontmost window, when it can be read.
///
/// Used to respect the excluded-apps setting before a screen capture.
pub fn frontmost_app() -> Option<String> {
    frontmost_window().map(|window| window.app)
}

/// A known front editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Editor {
    VsCode,
    Cursor,
    Windsurf,
    Zed,
    JetBrains,
    Xcode,
}

/// A recent workspace from an editor's state file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecentEntry {
    path: PathBuf,
    name: String,
}

/// Detect the most likely project folders, bounded by [`DEFAULT_BUDGET`].
///
/// `recent_dirs` are the folders the app has shared before (the manual config
/// value and the per-Series memory); they are offered last.
pub fn detect(recent_dirs: &[PathBuf]) -> Vec<ProjectCandidate> {
    detect_within(recent_dirs, DEFAULT_BUDGET)
}

/// Like [`detect`], with an explicit budget. Returns candidates ranked by
/// source (editor, then terminal, then recent repo) with duplicates removed.
pub fn detect_within(recent_dirs: &[PathBuf], budget: Duration) -> Vec<ProjectCandidate> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let deadline = Instant::now() + budget;
    let mut candidates: Vec<ProjectCandidate> = Vec::new();

    if let Some(front) = frontmost_window() {
        if let Some(editor) = editor_for_app(&front.app)
            && let Some(name) = title_project_name(&front.app, &front.title)
        {
            let recents = editor_recents(editor, &home);
            if let Some(path) = resolve_project(&name, &recents, &common_roots(&home)) {
                candidates.push(ProjectCandidate {
                    path,
                    source: CandidateSource::Editor,
                    app_name: front.app.clone(),
                });
            }
        }
        if terminal_for_app(&front.app).is_some()
            && let Some((cwd, _)) = newest_shell_cwd(front.pid)
        {
            candidates.push(ProjectCandidate {
                path: cwd,
                source: CandidateSource::Terminal,
                app_name: front.app.clone(),
            });
        }
    }

    if Instant::now() < deadline {
        for dir in recent_dirs {
            candidates.push(ProjectCandidate {
                path: dir.clone(),
                source: CandidateSource::RecentRepo,
                app_name: "Recent".to_owned(),
            });
        }
    }

    rank_candidates(candidates, &home)
}

/// The known front editor for an app (owner) name.
fn editor_for_app(app: &str) -> Option<Editor> {
    let app = app.trim().to_ascii_lowercase();
    if app.is_empty() {
        return None;
    }
    if app.contains("cursor") {
        return Some(Editor::Cursor);
    }
    if app.contains("windsurf") {
        return Some(Editor::Windsurf);
    }
    if app.contains("zed") {
        return Some(Editor::Zed);
    }
    if app.contains("xcode") {
        return Some(Editor::Xcode);
    }
    if app == "code"
        || app.contains("visual studio code")
        || app.contains("vscode")
        || app.contains("code - insiders")
        || app.contains("code-insiders")
    {
        return Some(Editor::VsCode);
    }
    if JETBRAINS.iter().any(|ide| app.contains(ide)) {
        return Some(Editor::JetBrains);
    }
    None
}

/// Known terminal owner names.
fn terminal_for_app(app: &str) -> Option<&'static str> {
    let app = app.trim().to_ascii_lowercase();
    if app.is_empty() {
        return None;
    }
    if app.contains("iterm") {
        return Some("iTerm2");
    }
    if app.contains("warp") {
        return Some("Warp");
    }
    if app.contains("ghostty") {
        return Some("Ghostty");
    }
    if app.contains("kitty") {
        return Some("kitty");
    }
    if app.contains("wezterm") {
        return Some("WezTerm");
    }
    if app.contains("alacritty") {
        return Some("Alacritty");
    }
    if app.contains("terminal") {
        return Some("Terminal");
    }
    None
}

/// JetBrains IDE owner-name fragments.
const JETBRAINS: &[&str] = &[
    "intellij",
    "pycharm",
    "webstorm",
    "goland",
    "clion",
    "rider",
    "rustrover",
    "phpstorm",
    "rubymine",
    "datagrip",
    "dataspell",
    "android studio",
    "appcode",
    "aqua",
    "fleet",
    "mps",
];

/// Split a window title on the dash separators editors use.
fn segments(title: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    for chunk in title.split(['\u{2014}', '\u{2013}']) {
        for piece in chunk.split(" - ") {
            let piece = piece.trim();
            if !piece.is_empty() {
                parts.push(piece);
            }
        }
    }
    parts
}

/// True for the trailing app-name segment editors append to their titles.
fn is_editor_suffix(part: &str) -> bool {
    let part = part.trim().to_ascii_lowercase();
    matches!(
        part.as_str(),
        "visual studio code"
            | "code"
            | "code - insiders"
            | "code - exploration"
            | "cursor"
            | "windsurf"
            | "zed"
            | "zed preview"
            | "zed nightly"
    )
}

/// True when a name looks like a source file rather than a project folder.
fn looks_like_file(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() {
        return false;
    }
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "ts" | "tsx"
            | "js"
            | "jsx"
            | "py"
            | "rs"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "hpp"
            | "m"
            | "mm"
            | "rb"
            | "php"
            | "cs"
            | "json"
            | "md"
            | "html"
            | "css"
            | "scss"
            | "sh"
            | "toml"
            | "yaml"
            | "yml"
            | "txt"
            | "sql"
    )
}

/// Reduce a raw title segment to a plausible project folder name.
///
/// `[folder]` variants (`[my-project]`) are unwrapped before use.
fn clean_project_name(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    // VS Code marks an unsaved buffer with a leading dot; brackets mark a
    // folder in some window-title variants.
    let raw = raw.strip_prefix('●').unwrap_or(raw).trim();
    let raw = raw.strip_prefix('*').unwrap_or(raw).trim();
    let raw = raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(raw)
        .trim();
    let name = raw.rsplit('/').next().unwrap_or(raw).trim();
    let name = name.strip_suffix(" (Workspace)").unwrap_or(name).trim();
    let name = name
        .strip_suffix(".xcodeproj")
        .or_else(|| name.strip_suffix(".xcworkspace"))
        .or_else(|| name.strip_suffix(".code-workspace"))
        .unwrap_or(name)
        .trim();
    if name.is_empty() || looks_like_file(name) {
        return None;
    }
    Some(name.to_owned())
}

/// Split a `path:line:column` title segment into the file and the line.
///
/// A Windows drive letter (`C:\src\app.ts`) is not mistaken for a line number:
/// only trailing numeric parts count.
fn split_file_and_line(raw: &str) -> (Option<String>, Option<u32>) {
    let raw = raw.trim();
    if raw.is_empty() {
        return (None, None);
    }
    let raw = raw.strip_prefix('●').unwrap_or(raw).trim();
    let raw = raw.strip_prefix('*').unwrap_or(raw).trim();
    let parts: Vec<&str> = raw.split(':').collect();
    let mut cut = parts.len();
    while cut > 1 && parts[cut - 1].chars().all(|ch| ch.is_ascii_digit()) {
        cut -= 1;
    }
    let numbers = &parts[cut..];
    if parts.len() - cut > 2 {
        return (None, None);
    }
    let file = parts[..cut].join(":").trim().to_owned();
    if file.is_empty() || (!looks_like_file(&file) && !file.contains(['/', '\\'])) {
        return (None, None);
    }
    let line = numbers
        .first()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|line| *line > 0);
    (Some(file), line)
}

impl EditorWindow {
    /// Parse an editor window title into its project and file facts (C14 §1).
    ///
    /// VS Code, Cursor, Windsurf and Zed put the file first and the folder
    /// before the app name (`file.ts:12 — my-project — Cursor`); JetBrains IDEs
    /// and Xcode put the project first (`my-project – file.ts:12`). `[folder]`
    /// and a leading unsaved-buffer dot are tolerated.
    pub fn parse(app: &str, title: &str) -> Option<Self> {
        let editor = editor_for_app(app)?;
        let parts = segments(title);
        let (folder_raw, file_raw) = match editor {
            Editor::VsCode | Editor::Cursor | Editor::Windsurf | Editor::Zed => {
                let mut parts = parts;
                if parts.last().is_some_and(|last| is_editor_suffix(last)) {
                    parts.pop();
                }
                // The first segment is the file (it may be the only one); the
                // last non-app segment is the folder (a folder-only title still
                // names the project, because a file name is rejected as one).
                let folder = parts.last().copied();
                let file = parts.first().copied();
                (folder, file)
            }
            Editor::JetBrains | Editor::Xcode => {
                let folder = parts.first().copied();
                let file = parts.get(1).copied();
                (folder, file)
            }
        };
        let mut window = EditorWindow {
            app: app.to_owned(),
            ..EditorWindow::default()
        };
        if let Some(raw) = folder_raw {
            // A folder-only title still names the project.
            window.folder = clean_project_name(raw);
        }
        if let Some(raw) = file_raw {
            let (file, line) = split_file_and_line(raw);
            window.file = file;
            window.line = line;
        }
        (window.folder.is_some() || window.file.is_some()).then_some(window)
    }
}

/// The project folder name a window title names for `editor`.
pub fn title_project_name(editor_name: &str, title: &str) -> Option<String> {
    EditorWindow::parse(editor_name, title)?.folder
}

/// Parse an editor window title into its project and open file (C14 §1).
pub fn parse_editor_title(editor_name: &str, title: &str) -> Option<EditorWindow> {
    EditorWindow::parse(editor_name, title)
}

/// A `file://` URI as a path, with `%20` and friends decoded.
pub fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = if rest.starts_with('/') {
        rest.to_owned()
    } else if let Some(after) = rest.strip_prefix("localhost/") {
        format!("/{after}")
    } else {
        let slash = rest.find('/')?;
        rest[slash..].to_owned()
    };
    let decoded = percent_decode(&path);
    // Windows: VS Code writes `file:///c%3A/Users/...`, which decodes to
    // `/c:/Users/...`; the drive letter starts the real path.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(PathBuf::from(&decoded[1..]));
    }
    Some(PathBuf::from(decoded))
}

/// Decode `%XX` escapes (invalid escapes are left as-is).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A [`RecentEntry`] for a folder path, or `None` for a nameless path.
fn recent_entry(path: PathBuf) -> Option<RecentEntry> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    if name.is_empty() {
        return None;
    }
    Some(RecentEntry { path, name })
}

/// Parse a VS Code / Cursor / Windsurf `storage.json` document.
///
/// Only the plain-JSON parts are read: `windowsState.openedWindows[].folder`
/// (or `workspace`) and `windowsState.lastActiveWindow`. The SQLite
/// `state.vscdb` is deliberately not opened.
fn parse_vscode_storage(text: &str) -> Vec<RecentEntry> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(state) = value.get("windowsState") {
        if let Some(windows) = state
            .get("openedWindows")
            .and_then(|value| value.as_array())
        {
            for window in windows {
                push_vscode_window(&mut out, window);
            }
        }
        if let Some(last) = state.get("lastActiveWindow") {
            push_vscode_window(&mut out, last);
        }
    }
    // Newer VS Code builds also keep `history.recentlyOpenedPathsList`.
    if let Some(entries) = value
        .get("history")
        .and_then(|history| history.get("recentlyOpenedPathsList"))
        .and_then(|list| list.get("entries"))
        .and_then(|entries| entries.as_array())
    {
        for entry in entries {
            push_vscode_history_entry(&mut out, entry);
        }
    }
    out
}

/// One `history.recentlyOpenedPathsList.entries[]` record.
fn push_vscode_history_entry(out: &mut Vec<RecentEntry>, entry: &serde_json::Value) {
    for key in ["folderUri", "workspace"] {
        let Some(uri) = entry.get(key).and_then(|value| value.as_str()) else {
            continue;
        };
        let Some(path) = decode_file_uri(uri) else {
            continue;
        };
        let is_workspace_file = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext == "code-workspace");
        let path = if key == "workspace" && is_workspace_file {
            path.parent().map(Path::to_path_buf).unwrap_or(path)
        } else {
            path
        };
        if let Some(entry) = recent_entry(path)
            && !out.contains(&entry)
        {
            out.push(entry);
        }
        return;
    }
}

fn push_vscode_window(out: &mut Vec<RecentEntry>, window: &serde_json::Value) {
    for key in ["folder", "workspace"] {
        let Some(uri) = window.get(key).and_then(|value| value.as_str()) else {
            continue;
        };
        let Some(path) = decode_file_uri(uri) else {
            continue;
        };
        // A `.code-workspace` file names its containing folder.
        let is_workspace_file = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext == "code-workspace");
        let path = if key == "workspace" && is_workspace_file {
            path.parent().map(Path::to_path_buf).unwrap_or(path)
        } else {
            path
        };
        if let Some(entry) = recent_entry(path)
            && !out.contains(&entry)
        {
            out.push(entry);
        }
        return;
    }
}

/// Parse a JetBrains `recentProjects.xml` document.
///
/// Reads the `recentPaths` list; `$USER_HOME$` is expanded to `home`.
fn parse_jetbrains_recent_projects(xml: &str, home: &Path) -> Vec<RecentEntry> {
    let Some(start) = xml.find("name=\"recentPaths\"") else {
        return Vec::new();
    };
    let tail = &xml[start..];
    let Some(list_start) = tail.find("<list>") else {
        return Vec::new();
    };
    let after = &tail[list_start..];
    let end = after.find("</list>").unwrap_or(after.len());
    let list = &after[..end];

    let home = home.to_string_lossy();
    let mut out = Vec::new();
    let mut rest = list;
    while let Some(index) = rest.find("value=\"") {
        let value_start = index + "value=\"".len();
        let Some(close) = rest[value_start..].find('"') else {
            break;
        };
        let raw = &rest[value_start..value_start + close];
        rest = &rest[value_start + close..];
        let expanded = raw.replace("$USER_HOME$", &home);
        if let Some(entry) = recent_entry(PathBuf::from(expanded))
            && !out.contains(&entry)
        {
            out.push(entry);
        }
    }
    out
}

/// The recent workspaces an editor keeps in plain state files.
fn editor_recents(editor: Editor, home: &Path) -> Vec<RecentEntry> {
    // VS Code and JetBrains keep their state under the platform config dir
    // (`~/Library/Application Support` on macOS, `%APPDATA%` on Windows).
    let support =
        dirs::config_dir().unwrap_or_else(|| home.join("Library").join("Application Support"));
    match editor {
        Editor::VsCode | Editor::Cursor | Editor::Windsurf => {
            let folder = match editor {
                Editor::VsCode => "Code",
                Editor::Cursor => "Cursor",
                Editor::Windsurf => "Windsurf",
                _ => return Vec::new(),
            };
            let path = support
                .join(folder)
                .join("User")
                .join("globalStorage")
                .join("storage.json");
            fs::read_to_string(path)
                .map(|text| parse_vscode_storage(&text))
                .unwrap_or_default()
        }
        Editor::JetBrains => {
            let base = support.join("JetBrains");
            let mut out = Vec::new();
            if let Ok(entries) = fs::read_dir(&base) {
                for entry in entries.flatten() {
                    let file = entry.path().join("options").join("recentProjects.xml");
                    if let Ok(text) = fs::read_to_string(&file) {
                        out.extend(parse_jetbrains_recent_projects(&text, home));
                    }
                }
            }
            out
        }
        // Zed keeps its workspace list in SQLite and Xcode in a binary plist;
        // both are deliberately not read here, so those editors resolve through
        // the common roots instead.
        Editor::Zed | Editor::Xcode => Vec::new(),
    }
}

/// Common folders a project might live in, for editors without readable state.
fn common_roots(home: &Path) -> Vec<PathBuf> {
    [
        "Code",
        "Developer",
        "Projects",
        "project",
        "projects",
        "src",
        "workspace",
        "workspaces",
        "repos",
        "repositories",
        "Documents",
        "Desktop",
    ]
    .iter()
    .map(|name| home.join(name))
    .filter(|path| path.is_dir())
    .collect()
}

/// Resolve a project name against the editor's recents, then the common roots.
fn resolve_project(name: &str, recents: &[RecentEntry], roots: &[PathBuf]) -> Option<PathBuf> {
    for entry in recents {
        if entry.name.eq_ignore_ascii_case(name) && entry.path.is_dir() {
            return Some(entry.path.clone());
        }
    }
    for root in roots {
        let candidate = root.join(name);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// True for paths that must never be offered as a project.
fn is_system_path(path: &Path) -> bool {
    const SYSTEM: &[&str] = &[
        "/System",
        "/Library",
        "/usr",
        "/bin",
        "/sbin",
        "/dev",
        "/Applications",
        "/opt",
        "/cores",
        "/private/etc",
        "/private/var/db",
        "/private/var/root",
        "/var/db",
        "/var/root",
    ];
    if SYSTEM.iter().any(|prefix| path.starts_with(prefix)) {
        return true;
    }
    // Any `Library` folder inside the home (Application Support, Caches, …).
    path.components()
        .any(|component| component.as_os_str() == "Library")
}

/// Walk up from `start` to the enclosing git root, or return `start`.
fn git_root(start: &Path) -> PathBuf {
    let mut current = start.to_path_buf();
    loop {
        if current.join(".git").exists() {
            return current;
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => return start.to_path_buf(),
        }
    }
}

/// Normalise one candidate: a real directory inside `home`, not `home` itself,
/// not a system path, and its git root when it is inside a repo.
fn normalise(path: &Path, home: &Path) -> Option<PathBuf> {
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let canonical = fs::canonicalize(path).ok()?;
    if !canonical.is_dir() || canonical == home || !canonical.starts_with(&home) {
        return None;
    }
    if is_system_path(&canonical) {
        return None;
    }
    let root = git_root(&canonical);
    let root = fs::canonicalize(&root).unwrap_or(root);
    if root != home && root.starts_with(&home) && !is_system_path(&root) {
        Some(root)
    } else {
        Some(canonical)
    }
}

/// Normalise, de-duplicate and rank the raw candidates.
fn rank_candidates(candidates: Vec<ProjectCandidate>, home: &Path) -> Vec<ProjectCandidate> {
    let mut sorted = candidates;
    sorted.sort_by_key(|candidate| candidate.source.rank());
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for candidate in sorted {
        let Some(path) = normalise(&candidate.path, home) else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        out.push(ProjectCandidate {
            path,
            source: candidate.source,
            app_name: candidate.app_name,
        });
    }
    out
}

/// The frontmost window (owner name, title and pid), or `None`.
#[cfg(target_os = "macos")]
fn frontmost_window() -> Option<FrontWindow> {
    // Window titles need Screen Recording; without it owner names still work,
    // so editor detection degrades to "no title" instead of failing.
    let titles_available = matches!(
        crate::permissions::screen_status(),
        crate::permissions::Permission::Granted
    );
    let windows = xcap::Window::all().ok()?;
    for window in windows {
        if window.is_focused().unwrap_or(false) {
            return Some(FrontWindow {
                app: window.app_name().unwrap_or_default(),
                title: if titles_available {
                    window.title().unwrap_or_default()
                } else {
                    String::new()
                },
                pid: window.pid().unwrap_or(0),
            });
        }
    }
    None
}

/// The frontmost window via `GetForegroundWindow` and `GetWindowText` (C14 §1).
#[cfg(target_os = "windows")]
fn frontmost_window() -> Option<FrontWindow> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut title_buffer = [0u16; 512];
    let title_len = unsafe { GetWindowTextW(hwnd, &mut title_buffer) };
    let title_len = usize::try_from(title_len.max(0))
        .unwrap_or(0)
        .min(title_buffer.len());
    let title = String::from_utf16_lossy(&title_buffer[..title_len]);

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let app = process_image_name(pid).unwrap_or_default();
    Some(FrontWindow { app, title, pid })
}

/// The executable name of `pid`, without `.exe` (Windows).
#[cfg(target_os = "windows")]
fn process_image_name(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.ok()?;
    let path = String::from_utf16_lossy(&buffer[..size as usize]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path);
    Some(name.strip_suffix(".exe").unwrap_or(name).to_owned())
}

/// The frontmost window; no detection off macOS and Windows.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn frontmost_window() -> Option<FrontWindow> {
    None
}

/// The cwd and start time of the most recently started shell child of `app_pid`.
#[cfg(target_os = "macos")]
fn newest_shell_cwd(app_pid: u32) -> Option<(PathBuf, u64)> {
    let mut buffer = vec![0i32; 1024];
    // SAFETY: the buffer is sized in bytes and owned for the call; the kernel
    // writes at most that many bytes and reports how many.
    let written = unsafe {
        libc::proc_listchildpids(
            app_pid as libc::pid_t,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * std::mem::size_of::<i32>()) as i32,
        )
    };
    if written <= 0 {
        return None;
    }
    let count = (written as usize / std::mem::size_of::<i32>()).min(buffer.len());
    buffer.truncate(count);

    buffer
        .into_iter()
        .filter(|pid| *pid > 0 && is_shell(*pid))
        .filter_map(|pid| process_cwd(pid).map(|cwd| (cwd, process_start(pid))))
        .max_by_key(|(_, start)| *start)
}

/// No terminal cwd detection off macOS.
#[cfg(not(target_os = "macos"))]
fn newest_shell_cwd(_app_pid: u32) -> Option<(PathBuf, u64)> {
    None
}

/// True when `pid` runs a known shell.
#[cfg(target_os = "macos")]
fn is_shell(pid: i32) -> bool {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is `PROC_PIDPATHINFO_MAXSIZE` bytes, the size the
    // kernel expects.
    let written =
        unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if written <= 0 {
        return false;
    }
    let path = String::from_utf8_lossy(&buffer[..written as usize]).into_owned();
    let name = path.rsplit('/').next().unwrap_or(&path);
    matches!(
        name,
        "zsh" | "bash" | "fish" | "sh" | "dash" | "ksh" | "tcsh" | "nu" | "elvish" | "xonsh"
    )
}

/// The current working directory of `pid`, via `PROC_PIDVNODEPATHINFO`.
#[cfg(target_os = "macos")]
fn process_cwd(pid: i32) -> Option<PathBuf> {
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    // SAFETY: `info` is a zeroed, correctly sized buffer for this flavor.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: `proc_pidinfo` reported a full write.
    let info = unsafe { info.assume_init() };
    // `vip_path` is `[[c_char; 32]; 32]`, i.e. `MAXPATHLEN` bytes.
    // SAFETY: the array is 1024 contiguous bytes owned by `info`.
    let raw: &[libc::c_char] =
        unsafe { std::slice::from_raw_parts(info.pvi_cdir.vip_path.as_ptr().cast(), 1024) };
    let end = raw.iter().position(|byte| *byte == 0)?;
    let bytes: Vec<u8> = raw[..end].iter().map(|byte| *byte as u8).collect();
    let path = PathBuf::from(String::from_utf8_lossy(&bytes).into_owned());
    (!path.as_os_str().is_empty()).then_some(path)
}

/// The process start time (seconds since the epoch), or 0 when unknown.
#[cfg(target_os = "macos")]
fn process_start(pid: i32) -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: `info` is a zeroed, correctly sized buffer for this flavor.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return 0;
    }
    // SAFETY: `proc_pidinfo` reported a full write.
    unsafe { info.assume_init() }.pbi_start_tvsec
}

/// Resolve an already-parsed editor window to an absolute project folder.
///
/// Used by the 4-second coach detection loop, which reads the frontmost window
/// once and keeps the file/line too. Returns `None` when the folder name cannot
/// be resolved to a directory.
pub fn resolve_editor_project(window: &EditorWindow) -> Option<ProjectCandidate> {
    let home = dirs::home_dir()?;
    let editor = editor_for_app(&window.app)?;
    let name = window.folder.as_deref()?;
    let recents = editor_recents(editor, &home);
    let path = resolve_project(name, &recents, &common_roots(&home))?;
    Some(ProjectCandidate {
        path,
        source: CandidateSource::Editor,
        app_name: window.app.clone(),
    })
}

/// Resolve a bare project name against every editor's recents and the common
/// code roots (C14 §1 candidate 3, from a server `project.hint` without a path).
pub fn resolve_project_name(name: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let mut recents = Vec::new();
    for editor in [
        Editor::VsCode,
        Editor::Cursor,
        Editor::Windsurf,
        Editor::JetBrains,
        Editor::Zed,
        Editor::Xcode,
    ] {
        recents.extend(editor_recents(editor, &home));
    }
    resolve_project(name.trim(), &recents, &common_roots(&home))
}

/// True when `path` is inside `folder` (or the same folder).
pub fn folder_contains(folder: &Path, path: &Path) -> bool {
    let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.starts_with(&folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editors_are_recognised_by_owner_name() {
        assert_eq!(editor_for_app("Code"), Some(Editor::VsCode));
        assert_eq!(editor_for_app("Visual Studio Code"), Some(Editor::VsCode));
        assert_eq!(editor_for_app("Cursor"), Some(Editor::Cursor));
        assert_eq!(editor_for_app("Windsurf"), Some(Editor::Windsurf));
        assert_eq!(editor_for_app("Zed"), Some(Editor::Zed));
        assert_eq!(editor_for_app("Xcode"), Some(Editor::Xcode));
        assert_eq!(editor_for_app("IntelliJ IDEA"), Some(Editor::JetBrains));
        assert_eq!(editor_for_app("PyCharm"), Some(Editor::JetBrains));
        assert_eq!(editor_for_app("Android Studio"), Some(Editor::JetBrains));
        assert_eq!(editor_for_app("Safari"), None);
        assert_eq!(editor_for_app(""), None);
    }

    #[test]
    fn terminals_are_recognised_by_owner_name() {
        assert_eq!(terminal_for_app("Terminal"), Some("Terminal"));
        assert_eq!(terminal_for_app("iTerm2"), Some("iTerm2"));
        assert_eq!(terminal_for_app("Warp"), Some("Warp"));
        assert_eq!(terminal_for_app("Ghostty"), Some("Ghostty"));
        assert_eq!(terminal_for_app("Safari"), None);
    }

    #[test]
    fn vscode_family_titles_take_the_last_non_app_segment() {
        assert_eq!(
            title_project_name(
                "Code",
                "app.ts \u{2014} my-project \u{2014} Visual Studio Code"
            ),
            Some("my-project".to_owned())
        );
        assert_eq!(
            title_project_name("Code", "my-project - Visual Studio Code"),
            Some("my-project".to_owned())
        );
        assert_eq!(
            title_project_name("Cursor", "main.py \u{2014} acme-api \u{2014} Cursor"),
            Some("acme-api".to_owned())
        );
        assert_eq!(
            title_project_name("Windsurf", "index.tsx - frontend - Windsurf"),
            Some("frontend".to_owned())
        );
        assert_eq!(
            title_project_name("Zed", "lib.rs \u{2014} fox-app \u{2014} Zed"),
            Some("fox-app".to_owned())
        );
        // A lone source file is not a project.
        assert_eq!(
            title_project_name("Code", "app.ts - Visual Studio Code"),
            None
        );
        assert_eq!(title_project_name("Code", "Visual Studio Code"), None);
    }

    #[test]
    fn jetbrains_and_xcode_titles_take_the_first_segment() {
        assert_eq!(
            title_project_name("IntelliJ IDEA", "backend-service \u{2013} Main.java"),
            Some("backend-service".to_owned())
        );
        assert_eq!(
            title_project_name("PyCharm", "ml-pipeline \u{2013} train.py"),
            Some("ml-pipeline".to_owned())
        );
        assert_eq!(
            title_project_name("Xcode", "MyApp \u{2014} AppDelegate.swift"),
            Some("MyApp".to_owned())
        );
        assert_eq!(
            title_project_name("Xcode", "MyApp.xcodeproj \u{2014} ContentView.swift"),
            Some("MyApp".to_owned())
        );
        // A path-shaped segment keeps only its last component.
        assert_eq!(
            title_project_name("PyCharm", "$USER_HOME$/Code/api \u{2013} main.py"),
            Some("api".to_owned())
        );
    }

    #[test]
    fn file_uris_are_decoded() {
        assert_eq!(
            decode_file_uri("file:///Users/me/My%20Project"),
            Some(PathBuf::from("/Users/me/My Project"))
        );
        assert_eq!(
            decode_file_uri("file://localhost/Users/me/x"),
            Some(PathBuf::from("/Users/me/x"))
        );
        assert_eq!(
            decode_file_uri("file://host/Users/me/x"),
            Some(PathBuf::from("/Users/me/x"))
        );
        assert_eq!(decode_file_uri("https://example.com/x"), None);
        assert_eq!(percent_decode("a%2Fb%zz"), "a/b%zz");
    }

    #[test]
    fn vscode_storage_yields_open_windows_and_the_last_active_one() {
        let text = r#"{
            "windowsState": {
                "openedWindows": [
                    {"folder": "file:///Users/me/Code/one"},
                    {"folder": "file:///Users/me/Code/two"},
                    {"workspace": "file:///Users/me/Code/team/team.code-workspace"}
                ],
                "lastActiveWindow": {"folder": "file:///Users/me/Code/three"}
            }
        }"#;
        let entries = parse_vscode_storage(text);
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["one", "two", "team", "three"]);
        assert_eq!(entries[2].path, PathBuf::from("/Users/me/Code/team"));

        // Newer builds keep the history list instead of the window list.
        let history = r#"{
            "history": {"recentlyOpenedPathsList": {"entries": [
                {"folderUri": "file:///Users/me/Code/history-project"},
                {"fileUri": "file:///Users/me/Code/history-project/app.ts"},
                {"workspace": "file:///Users/me/Code/team/team.code-workspace"}
            ]}}
        }"#;
        let entries = parse_vscode_storage(history);
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["history-project", "team"]);
    }

    #[test]
    fn malformed_vscode_storage_is_empty() {
        assert!(parse_vscode_storage("{not json").is_empty());
        assert!(parse_vscode_storage("{}").is_empty());
    }

    #[test]
    fn jetbrains_recent_projects_expand_the_home_variable() {
        let xml = r#"<application>
          <component name="RecentProjectsManager">
            <option name="recentPaths">
              <list>
                <option value="$USER_HOME$/Code/alpha" />
                <option value="$USER_HOME$/Code/beta" />
              </list>
            </option>
            <option name="lastOpenedProject" value="$USER_HOME$/Code/alpha" />
          </component>
        </application>"#;
        let entries = parse_jetbrains_recent_projects(xml, Path::new("/Users/me"));
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "beta"]);
        assert_eq!(entries[0].path, PathBuf::from("/Users/me/Code/alpha"));
    }

    #[test]
    fn malformed_jetbrains_xml_is_empty() {
        assert!(
            parse_jetbrains_recent_projects("<application/>", Path::new("/Users/me")).is_empty()
        );
    }

    #[test]
    fn project_names_resolve_against_recents_then_roots() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let recents = vec![RecentEntry {
            path: temp.path().join("recent-target"),
            name: "recent-target".to_owned(),
        }];
        fs::create_dir_all(&recents[0].path).expect("mkdir");
        let roots = vec![temp.path().to_path_buf()];
        assert_eq!(
            resolve_project("recent-target", &recents, &roots),
            Some(recents[0].path.clone())
        );

        fs::create_dir_all(temp.path().join("root-target")).expect("mkdir");
        assert_eq!(
            resolve_project("root-target", &recents, &roots),
            Some(temp.path().join("root-target"))
        );
        assert_eq!(resolve_project("missing", &recents, &roots), None);
    }

    #[test]
    fn git_root_is_found_by_walking_up() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let repo = temp.path().join("repo");
        let nested = repo.join("src").join("deep");
        fs::create_dir_all(&nested).expect("mkdir");
        fs::create_dir_all(repo.join(".git")).expect("mkdir");
        assert_eq!(git_root(&nested), repo);
        // Outside a repo the folder itself is returned.
        let plain = temp.path().join("plain");
        fs::create_dir_all(&plain).expect("mkdir");
        assert_eq!(git_root(&plain), plain);
    }

    #[test]
    fn editor_titles_yield_project_file_and_line() {
        // VS Code family: file first, folder before the app name.
        let window = EditorWindow::parse(
            "Code",
            "app.ts \u{2014} my-project \u{2014} Visual Studio Code",
        )
        .expect("window");
        assert_eq!(window.folder.as_deref(), Some("my-project"));
        assert_eq!(window.file.as_deref(), Some("app.ts"));
        assert_eq!(window.line, None);

        let window = EditorWindow::parse(
            "Cursor",
            "list.py:58:12 \u{2014} api-server \u{2014} Cursor",
        )
        .expect("window");
        assert_eq!(window.folder.as_deref(), Some("api-server"));
        assert_eq!(window.file.as_deref(), Some("list.py"));
        assert_eq!(window.line, Some(58));

        // An unsaved buffer marks the file with a dot.
        let window = EditorWindow::parse(
            "Windsurf",
            "\u{25cf} main.rs \u{2014} fox-app \u{2014} Windsurf",
        )
        .expect("window");
        assert_eq!(window.folder.as_deref(), Some("fox-app"));
        assert_eq!(window.file.as_deref(), Some("main.rs"));

        // `[folder]` is unwrapped.
        let window =
            EditorWindow::parse("Code", "[my-project] - Visual Studio Code").expect("window");
        assert_eq!(window.folder.as_deref(), Some("my-project"));
        assert_eq!(window.file, None);

        // A lone file names no folder.
        let window = EditorWindow::parse("Code", "app.ts - Visual Studio Code").expect("window");
        assert_eq!(window.folder, None);
        assert_eq!(window.file.as_deref(), Some("app.ts"));

        // JetBrains: project first, then the file and its line.
        let window =
            EditorWindow::parse("PyCharm", "backend-service \u{2013} main.py:42").expect("window");
        assert_eq!(window.folder.as_deref(), Some("backend-service"));
        assert_eq!(window.file.as_deref(), Some("main.py"));
        assert_eq!(window.line, Some(42));

        let window = EditorWindow::parse("IntelliJ IDEA", "ml-pipeline \u{2013} train.py:12:3")
            .expect("window");
        assert_eq!(window.folder.as_deref(), Some("ml-pipeline"));
        assert_eq!(window.file.as_deref(), Some("train.py"));
        assert_eq!(window.line, Some(12));

        // Xcode: project (often `.xcodeproj`) first.
        let window =
            EditorWindow::parse("Xcode", "MyApp \u{2014} AppDelegate.swift").expect("window");
        assert_eq!(window.folder.as_deref(), Some("MyApp"));
        assert_eq!(window.file.as_deref(), Some("AppDelegate.swift"));

        let window = EditorWindow::parse("Xcode", "MyApp.xcodeproj \u{2014} ContentView.swift")
            .expect("window");
        assert_eq!(window.folder.as_deref(), Some("MyApp"));

        // A path segment keeps only the file name and the line.
        let window = EditorWindow::parse(
            "Code",
            "src/api/list.py:7 \u{2014} api-server \u{2014} Visual Studio Code",
        )
        .expect("window");
        assert_eq!(window.file.as_deref(), Some("src/api/list.py"));
        assert_eq!(window.line, Some(7));

        // Not an editor, or no useful segment.
        assert!(
            EditorWindow::parse("Safari", "app.ts \u{2014} my-project \u{2014} Safari").is_none()
        );
        assert!(EditorWindow::parse("Code", "Visual Studio Code").is_none());
    }

    #[test]
    fn a_windows_drive_letter_is_not_a_line_number() {
        let (file, line) = split_file_and_line(r"C:\src\app.ts");
        assert_eq!(file.as_deref(), Some(r"C:\src\app.ts"));
        assert_eq!(line, None);
        let (file, line) = split_file_and_line(r"C:\src\app.ts:58");
        assert_eq!(file.as_deref(), Some(r"C:\src\app.ts"));
        assert_eq!(line, Some(58));
        // Too many numeric parts: not a file:line column.
        assert!(split_file_and_line("12:13:14").0.is_none());
    }

    /// The path part of a `file://` URI as VS Code writes it: forward slashes,
    /// a leading `/` before a Windows drive, `:` and spaces escaped.
    fn uri_path(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        let text = if text.starts_with('/') {
            text
        } else {
            format!("/{text}")
        };
        text.replace(' ', "%20").replace(':', "%3A")
    }

    #[test]
    fn a_vscode_windows_uri_keeps_its_drive_letter() {
        assert_eq!(
            decode_file_uri("file:///c%3A/Users/me/My%20Project"),
            Some(PathBuf::from("c:/Users/me/My Project"))
        );
    }

    #[test]
    fn recent_folders_resolve_from_sample_editor_state() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let home = temp.path();
        let project = home.join("Code").join("api-server");
        fs::create_dir_all(&project).expect("mkdir");

        let storage = format!(
            r#"{{
            "windowsState": {{
                "openedWindows": [
                    {{"folder": "file://{code}/api-server"}},
                    {{"folder": "file://{code}/other"}}
                ],
                "lastActiveWindow": {{"folder": "file://{code}/api-server"}}
            }}
        }}"#,
            code = uri_path(&home.join("Code"))
        );
        let entries = parse_vscode_storage(&storage);
        // The name resolves case-insensitively against the stored path.
        assert_eq!(
            resolve_project("API-Server", &entries, &[]),
            Some(project.clone())
        );

        let xml = r#"<application>
          <component name="RecentProjectsManager">
            <option name="recentPaths">
              <list>
                <option value="$USER_HOME$/Code/api-server" />
              </list>
            </option>
          </component>
        </application>"#;
        let entries = parse_jetbrains_recent_projects(xml, home);
        assert_eq!(
            resolve_project("api-server", &entries, &[]),
            Some(project),
            "a JetBrains fixture resolves the same folder"
        );
    }

    #[test]
    fn candidates_are_normalised_and_ranked() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let home = temp.path();
        let repo = home.join("repo");
        fs::create_dir_all(repo.join("src")).expect("mkdir");
        fs::create_dir_all(repo.join(".git")).expect("mkdir");
        let outside = home.join("Library").join("Caches");
        fs::create_dir_all(&outside).expect("mkdir");

        let candidates = vec![
            ProjectCandidate {
                path: repo.join("src"),
                source: CandidateSource::RecentRepo,
                app_name: "Recent".to_owned(),
            },
            ProjectCandidate {
                path: repo.clone(),
                source: CandidateSource::Editor,
                app_name: "Code".to_owned(),
            },
            ProjectCandidate {
                path: outside,
                source: CandidateSource::Terminal,
                app_name: "Terminal".to_owned(),
            },
            ProjectCandidate {
                path: home.to_path_buf(),
                source: CandidateSource::RecentRepo,
                app_name: "Recent".to_owned(),
            },
        ];

        let ranked = rank_candidates(candidates, home);
        assert_eq!(ranked.len(), 1, "the repo wins and the rest are dropped");
        assert_eq!(ranked[0].path, fs::canonicalize(&repo).expect("canonical"));
        assert_eq!(ranked[0].source, CandidateSource::Editor);
    }

    #[test]
    fn system_and_outside_home_paths_are_rejected() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let home = temp.path().join("home");
        fs::create_dir_all(&home).expect("mkdir");
        let inside = home.join("project");
        fs::create_dir_all(&inside).expect("mkdir");
        assert_eq!(
            normalise(&inside, &home),
            Some(fs::canonicalize(&inside).expect("canonical"))
        );
        assert_eq!(normalise(&home, &home), None, "home itself is rejected");

        let outside = temp.path().join("elsewhere");
        fs::create_dir_all(&outside).expect("mkdir");
        assert_eq!(normalise(&outside, &home), None);

        let library = home.join("Library").join("Application Support");
        fs::create_dir_all(&library).expect("mkdir");
        assert_eq!(normalise(&library, &home), None);
    }

    #[test]
    fn detection_is_time_limited() {
        // The probe never errors or hangs, whatever the machine's front window
        // is; a tiny budget is still honoured.
        let started = Instant::now();
        let _ = detect_within(&[], Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
