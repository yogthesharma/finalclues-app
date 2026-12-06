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
