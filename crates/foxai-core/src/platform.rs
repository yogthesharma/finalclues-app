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
}
