//! Client identity constants shared by the CLI and the future GUI.

/// The product string sent to fox-api and fox-realtime.
pub const CLIENT_PREFIX: &str = "fox-app";

/// Platform string sent in C2 requests: `macos-arm64`, `macos-x64`,
/// `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64` or `unknown`.
pub fn platform() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "macos-x64"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        "windows-arm64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-arm64"
    } else {
        "unknown"
    }
}

/// The operating system for telemetry properties: `macos`, `windows`, `linux`
/// or `unknown`.
pub fn os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// The CPU architecture for telemetry properties: `arm64`, `x64`, `x86` or
/// `unknown`.
pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else {
        "unknown"
    }
}

/// The client version from the crate metadata.
pub fn version() -> semver::Version {
    semver::Version::parse(env!("CARGO_PKG_VERSION"))
        .expect("CARGO_PKG_VERSION is always a valid semver version")
}

/// The C1/C2/C3 client string, for example `fox-app/0.1.0`.
pub fn client_string() -> String {
    format!("{CLIENT_PREFIX}/{}", version())
}

/// Value for the HTTP `User-Agent` header.
pub fn user_agent() -> String {
    format!("{} ({})", client_string(), platform())
}

/// The human name of the app macOS asks about for Microphone, Screen Recording
/// and System Audio Recording.
///
/// FinalClues is normally launched from a terminal (`fclues start`), so macOS
/// attributes those permissions to the terminal app the user started it from,
/// not to FinalClues itself. This reads the environment the app inherited and
/// returns `None` for an unrecognised terminal; callers then say "your terminal
/// app".
pub fn permission_owner_name() -> Option<String> {
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let bundle_id = std::env::var("__CFBundleIdentifier").ok();
    let cursor_hint = std::env::var_os("CURSOR_TRACE_ID").is_some()
        || std::env::var_os("CURSOR_CHANNEL").is_some();
    permission_owner_from_env(term_program.as_deref(), bundle_id.as_deref(), cursor_hint)
}

/// The pure mapping behind [`permission_owner_name`], so it can be unit tested
/// without touching the process environment.
fn permission_owner_from_env(
    term_program: Option<&str>,
    bundle_id: Option<&str>,
    cursor_hint: bool,
) -> Option<String> {
    if let Some(bundle_id) = bundle_id
        && let Some(name) = bundle_owner(bundle_id)
    {
        // Cursor is a VS Code fork and can still report VS Code's bundle id.
        if name == "Visual Studio Code" && cursor_hint {
            return Some("Cursor".to_owned());
        }
        return Some(name.to_owned());
    }

    let term_program = term_program?;
    let name = match term_program {
        "Apple_Terminal" => "Terminal",
        "iTerm.app" => "iTerm",
        "WarpTerminal" => "Warp",
        "vscode" if cursor_hint => "Cursor",
        "vscode" => "Visual Studio Code",
        "ghostty" => "Ghostty",
        "WezTerm" => "WezTerm",
        "Hyper" => "Hyper",
        // tmux and anything else do not identify the real terminal app.
        _ => return None,
    };
    Some(name.to_owned())
}

/// The terminal app for a macOS bundle identifier, when it is one we know.
fn bundle_owner(bundle_id: &str) -> Option<&'static str> {
    match bundle_id {
        "com.apple.Terminal" => Some("Terminal"),
        "com.googlecode.iterm2" => Some("iTerm"),
        "dev.warp.Warp-Stable" => Some("Warp"),
        "com.microsoft.VSCode" => Some("Visual Studio Code"),
        "com.mitchellh.ghostty" => Some("Ghostty"),
        "net.kovidgoyal.kitty" => Some("kitty"),
        "com.github.wez.wezterm" => Some("WezTerm"),
        "co.zeit.hyper" => Some("Hyper"),
        "com.todesktop.230313mzl4w4u92" => Some("Cursor"),
        _ => None,
    }
}

/// A human-readable device name for the C2 device-code request: the machine
/// hostname when the platform exposes one, otherwise a generic name. `finalclues
/// login` and the settings window both use it so the website's approval page
/// shows the same device either way.
pub fn device_name() -> String {
    for variable in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(value) = std::env::var(variable) {
            let value = value.trim();
            if !value.is_empty() {
                return value.to_owned();
            }
        }
    }

    if let Ok(output) = std::process::Command::new("hostname").output() {
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !value.is_empty() {
            return value;
        }
    }

    format!("FinalClues on {}", platform())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_name_is_never_empty() {
        assert!(!device_name().trim().is_empty());
    }

    #[test]
    fn client_string_has_the_contract_shape() {
        assert_eq!(client_string(), format!("fox-app/{}", version()));
    }

    fn owner(
        term_program: Option<&str>,
        bundle_id: Option<&str>,
        cursor_hint: bool,
    ) -> Option<String> {
        permission_owner_from_env(term_program, bundle_id, cursor_hint)
    }

    #[test]
    fn permission_owner_maps_known_term_programs() {
        assert_eq!(
            owner(Some("Apple_Terminal"), None, false).as_deref(),
            Some("Terminal")
        );
        assert_eq!(
            owner(Some("iTerm.app"), None, false).as_deref(),
            Some("iTerm")
        );
        assert_eq!(
            owner(Some("WarpTerminal"), None, false).as_deref(),
            Some("Warp")
        );
        assert_eq!(
            owner(Some("ghostty"), None, false).as_deref(),
            Some("Ghostty")
        );
        assert_eq!(
            owner(Some("WezTerm"), None, false).as_deref(),
            Some("WezTerm")
        );
        assert_eq!(owner(Some("Hyper"), None, false).as_deref(), Some("Hyper"));
    }

    #[test]
    fn permission_owner_maps_known_bundle_identifiers() {
        assert_eq!(
            owner(None, Some("com.apple.Terminal"), false).as_deref(),
            Some("Terminal")
        );
        assert_eq!(
            owner(None, Some("com.googlecode.iterm2"), false).as_deref(),
            Some("iTerm")
        );
        assert_eq!(
            owner(None, Some("net.kovidgoyal.kitty"), false).as_deref(),
            Some("kitty")
        );
        assert_eq!(
            owner(None, Some("com.todesktop.230313mzl4w4u92"), false).as_deref(),
            Some("Cursor")
        );
    }

    #[test]
    fn permission_owner_prefers_cursor_for_vscode_hints() {
        assert_eq!(
            owner(Some("vscode"), None, false).as_deref(),
            Some("Visual Studio Code")
        );
        assert_eq!(owner(Some("vscode"), None, true).as_deref(), Some("Cursor"));
        assert_eq!(
            owner(None, Some("com.microsoft.VSCode"), true).as_deref(),
            Some("Cursor")
        );
    }

    #[test]
    fn permission_owner_is_unknown_for_tmux_and_unknowns() {
        assert_eq!(owner(Some("tmux"), None, false), None);
        assert_eq!(owner(None, None, false), None);
        assert_eq!(
            owner(Some("something"), Some("com.example.unknown"), false),
            None
        );
    }
}
