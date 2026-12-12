//! Storage for the long-lived refresh token.
//!
//! The refresh token is never written to `config.toml` or to logs. The default
//! store keeps it in a `credentials` file (mode 0600) inside the app data
//! directory, readable only by the user. The legacy OS keychain store is kept
//! for a one-time migration: ad-hoc signed macOS builds have no Developer ID,
//! so the keychain asks for the login password again after every update, while
//! a file in the user's own data directory does not.
//!
//! The in-memory implementation is for tests and for environments where a
//! persistent store is unavailable.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Keychain service name required by C1.
pub const KEYRING_SERVICE: &str = "finalclues";
/// Keychain account name required by C1.
pub const KEYRING_ACCOUNT: &str = "refresh_token";
/// File name of the credentials file inside the app data directory.
pub const CREDENTIALS_FILE: &str = "credentials";

/// Errors from a token store.
#[derive(Debug, Error)]
pub enum TokenStoreError {
    /// The OS keychain failed.
    #[error("OS keychain error: {0}")]
    Keyring(#[from] keyring::Error),
    /// The credentials file could not be read or written.
    #[error("credentials file error: {0}")]
    Io(#[from] std::io::Error),
    /// The credentials file is not valid JSON.
    #[error("credentials file is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Persists the refresh token across invocations.
pub trait TokenStore: Send + Sync {
    /// Return the stored refresh token, or `None` when the user is logged out.
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError>;
    /// Store (or replace) the refresh token.
    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError>;
    /// Delete the stored refresh token. Deleting a missing entry succeeds.
    fn delete_refresh_token(&self) -> Result<(), TokenStoreError>;
}

/// The contents of the `credentials` file.
#[derive(Debug, Serialize, Deserialize)]
struct Credentials {
    refresh_token: String,
}

/// Refresh token storage backed by the OS keychain.
///
/// Kept for the one-time migration to [`FileTokenStore`]; new code should use
/// the default store instead.
#[derive(Debug, Clone)]
pub struct KeyringTokenStore {
    service: String,
    account: String,
}

impl KeyringTokenStore {
    /// Create a store for the given keychain service and account.
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, TokenStoreError> {
        Ok(keyring::Entry::new(&self.service, &self.account)?)
    }
}

impl Default for KeyringTokenStore {
    fn default() -> Self {
        Self::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
    }
}

impl TokenStore for KeyringTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        match self.entry()?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        self.entry()?.set_password(token)?;
        Ok(())
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

/// Refresh token storage backed by a `credentials` file.
///
/// The file is written atomically (a temporary file in the same directory is
/// renamed over the target) and, on Unix, with mode 0600 inside a directory
/// created with mode 0700. The token is readable only by the user.
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    path: PathBuf,
}

impl FileTokenStore {
    /// Create a store whose `credentials` file lives in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            path: dir.into().join(CREDENTIALS_FILE),
        }
    }

    /// Create a store for an explicit credentials file path.
    pub fn with_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The credentials file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<Option<String>, TokenStoreError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let credentials: Credentials = serde_json::from_slice(&bytes)?;
        Ok(Some(credentials.refresh_token))
    }

    fn write(&self, token: &str) -> Result<(), TokenStoreError> {
        if let Some(parent) = self.path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            create_private_dir(parent)?;
        }
        let body = serde_json::to_vec(&Credentials {
            refresh_token: token.to_owned(),
        })?;
        let temp = self.temp_path();
        // A stale temporary file from a crashed write must not block us.
        let _ = std::fs::remove_file(&temp);
        write_private_file(&temp, &body)?;
        std::fs::rename(&temp, &self.path)?;
        Ok(())
    }

    fn temp_path(&self) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}.tmp", std::process::id()));
        self.path.with_file_name(name)
    }
}

impl Default for FileTokenStore {
    fn default() -> Self {
        Self::new(crate::paths::data_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }
}

impl TokenStore for FileTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        self.read()
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        self.write(token)
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

/// Create `dir` (and its parents) with mode 0700 on Unix.
fn create_private_dir(dir: &Path) -> Result<(), TokenStoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Create `path` with mode 0600 on Unix and write `body` to it.
fn write_private_file(path: &Path, body: &[u8]) -> Result<(), TokenStoreError> {
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        options
    };
    #[cfg(not(unix))]
    let options = {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        options
    };
    let mut file = options.open(path)?;
    file.write_all(body)?;
    file.sync_all()?;
    Ok(())
}

/// Caches the token of an inner store so a process does not read the backing
/// store repeatedly. `set` and `delete` update the cache.
pub struct CachedTokenStore {
    inner: Arc<dyn TokenStore>,
    cached: Mutex<Option<Option<String>>>,
}

impl CachedTokenStore {
    /// Wrap `inner` with an in-memory cache.
    pub fn new(inner: Arc<dyn TokenStore>) -> Self {
        Self {
            inner,
            cached: Mutex::new(None),
        }
    }
}

impl TokenStore for CachedTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        let mut cached = self
            .cached
            .lock()
            .expect("token cache lock is not poisoned");
        if let Some(token) = cached.as_ref() {
            return Ok(token.clone());
        }
        let token = self.inner.get_refresh_token()?;
        *cached = Some(token.clone());
        Ok(token)
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        self.inner.set_refresh_token(token)?;
        *self
            .cached
            .lock()
            .expect("token cache lock is not poisoned") = Some(Some(token.to_owned()));
        Ok(())
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        self.inner.delete_refresh_token()?;
        *self
            .cached
            .lock()
            .expect("token cache lock is not poisoned") = Some(None);
        Ok(())
    }
}

/// One-time migration from a legacy store to a primary store.
///
/// The first `get` checks the primary store; when it is empty, it reads the
/// legacy store once, writes the token to the primary store and deletes the
/// legacy entry. A legacy read error is logged and treated as signed out. The
/// primary store wins when it already holds a token.
pub struct MigratingTokenStore {
    primary: Arc<dyn TokenStore>,
    legacy: Arc<dyn TokenStore>,
    migrated: Mutex<bool>,
}

impl MigratingTokenStore {
    /// Migrate from `legacy` into `primary` on the first read.
    pub fn new(primary: Arc<dyn TokenStore>, legacy: Arc<dyn TokenStore>) -> Self {
        Self {
            primary,
            legacy,
            migrated: Mutex::new(false),
        }
    }

    fn migrate_once(&self) {
        let mut migrated = self
            .migrated
            .lock()
            .expect("migration lock is not poisoned");
        if *migrated {
            return;
        }
        *migrated = true;
        match self.primary.get_refresh_token() {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "could not read the credentials file");
                return;
            }
        }
        match self.legacy.get_refresh_token() {
            Ok(Some(token)) => {
                if let Err(err) = self.primary.set_refresh_token(&token) {
                    tracing::warn!(
                        error = %err,
                        "could not migrate the refresh token to the credentials file"
                    );
                    return;
                }
                match self.legacy.delete_refresh_token() {
                    Ok(()) => tracing::debug!("migrated the refresh token out of the keychain"),
                    Err(err) => {
                        tracing::debug!(error = %err, "could not delete the migrated keychain entry")
                    }
                }
            }
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "could not read the legacy keychain entry; treating as signed out"
                );
            }
        }
    }
}

impl TokenStore for MigratingTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        self.migrate_once();
        self.primary.get_refresh_token()
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        self.primary.set_refresh_token(token)
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        // Remove the file and any legacy keychain entry so logout is complete.
        let primary = self.primary.delete_refresh_token();
        if let Err(err) = self.legacy.delete_refresh_token() {
            tracing::debug!(error = %err, "could not delete the legacy keychain entry");
        }
        primary
    }
}

/// The default token store: a `credentials` file in the app data directory,
/// with a one-time migration from the legacy keychain entry.
///
/// The file is read on every call, never cached: the CLI and the app share it,
/// and the refresh token rotates on each use, so a cached copy in one process
/// would go stale (and reusing a rotated token revokes the device). A sign-in
/// or sign-out from a terminal is also picked up by the running app this way.
/// The store is one instance per process, so the keychain migration (the only
/// step that can show a keychain prompt) runs at most once per process.
///
/// When the data directory cannot be resolved it falls back to the keychain
/// alone, cached, which is the pre-file behaviour.
pub fn default_token_store() -> Arc<dyn TokenStore> {
    static STORE: std::sync::OnceLock<Arc<dyn TokenStore>> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| match crate::paths::data_dir() {
            Ok(dir) => {
                let file: Arc<dyn TokenStore> = Arc::new(FileTokenStore::new(dir));
                Arc::new(MigratingTokenStore::new(
                    file,
                    Arc::new(KeyringTokenStore::default()),
                ))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "could not resolve the data directory; falling back to the keychain"
                );
                Arc::new(CachedTokenStore::new(
                    Arc::new(KeyringTokenStore::default()),
                ))
            }
        })
        .clone()
}

/// In-memory token store used by tests and by `FOXAI_DISABLE_KEYCHAIN=1`.
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    token: Mutex<Option<String>>,
}

impl MemoryTokenStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a store that already holds `token`.
    pub fn with_token(token: impl Into<String>) -> Self {
        Self {
            token: Mutex::new(Some(token.into())),
        }
    }

    /// Return a copy of the current token without going through the trait.
    pub fn token(&self) -> Option<String> {
        self.token
            .lock()
            .expect("memory token store mutex is not poisoned")
            .clone()
    }
}

impl TokenStore for MemoryTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        Ok(self.token())
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        *self
            .token
            .lock()
            .expect("memory token store mutex is not poisoned") = Some(token.to_owned());
        Ok(())
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        *self
            .token
            .lock()
            .expect("memory token store mutex is not poisoned") = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A store that counts reads so the cache can be observed.
    #[derive(Default)]
    struct CountingStore {
        token: Mutex<Option<String>>,
        reads: AtomicUsize,
    }

    impl CountingStore {
        fn with_token(token: &str) -> Self {
            Self {
                token: Mutex::new(Some(token.to_owned())),
                reads: AtomicUsize::new(0),
            }
        }

        fn reads(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }
    }

    impl TokenStore for CountingStore {
        fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(self
                .token
                .lock()
                .expect("counting store mutex is not poisoned")
                .clone())
        }

        fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
            *self
                .token
                .lock()
                .expect("counting store mutex is not poisoned") = Some(token.to_owned());
            Ok(())
        }

        fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
            *self
                .token
                .lock()
                .expect("counting store mutex is not poisoned") = None;
            Ok(())
        }
    }

    /// A store whose reads always fail, to exercise migration error handling.
    struct FailingStore;

    impl TokenStore for FailingStore {
        fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
            Err(TokenStoreError::Io(std::io::Error::other("boom")))
        }

        fn set_refresh_token(&self, _token: &str) -> Result<(), TokenStoreError> {
            Ok(())
        }

        fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
            Ok(())
        }
    }

    #[test]
    fn file_store_round_trips_atomically() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = FileTokenStore::new(dir.path());

        assert_eq!(store.get_refresh_token().expect("read"), None);
        store.set_refresh_token("frt_abc").expect("write");
        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_abc".to_owned())
        );

        let body = std::fs::read_to_string(dir.path().join(CREDENTIALS_FILE)).expect("read file");
        assert!(body.contains("\"refresh_token\""));
        assert!(body.contains("frt_abc"));

        // No temporary file is left behind by the atomic rename.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp file left behind");

        store.delete_refresh_token().expect("delete");
        assert_eq!(store.get_refresh_token().expect("read"), None);
        // Deleting again succeeds.
        store.delete_refresh_token().expect("delete missing");
    }

    #[cfg(unix)]
    #[test]
    fn file_store_uses_private_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("nested");
        let store = FileTokenStore::new(&nested);
        store.set_refresh_token("frt_abc").expect("write");

        let file = std::fs::metadata(nested.join(CREDENTIALS_FILE)).expect("file metadata");
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
        let parent = std::fs::metadata(&nested).expect("dir metadata");
        assert_eq!(parent.permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn cache_reads_the_backing_store_once() {
        let inner = Arc::new(CountingStore::with_token("frt_abc"));
        let store = CachedTokenStore::new(inner.clone());

        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_abc".to_owned())
        );
        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_abc".to_owned())
        );
        assert_eq!(inner.reads(), 1);

        store.set_refresh_token("frt_def").expect("write");
        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_def".to_owned())
        );
        assert_eq!(inner.reads(), 1);

        store.delete_refresh_token().expect("delete");
        assert_eq!(store.get_refresh_token().expect("read"), None);
        assert_eq!(inner.reads(), 1);
    }

    #[test]
    fn migration_moves_the_token_and_clears_the_keychain() {
        let dir = tempfile::tempdir().expect("temp dir");
        let primary = Arc::new(FileTokenStore::new(dir.path()));
        let legacy = Arc::new(CountingStore::with_token("frt_legacy"));
        let store = MigratingTokenStore::new(primary.clone(), legacy.clone());

        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_legacy".to_owned())
        );
        // The token is now in the file.
        assert_eq!(
            primary.get_refresh_token().expect("read"),
            Some("frt_legacy".to_owned())
        );
        // The legacy store is read at most once, even across more reads.
        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_legacy".to_owned())
        );
        assert_eq!(legacy.reads(), 1);
        // ... and the migrated keychain entry is gone.
        assert_eq!(legacy.get_refresh_token().expect("read"), None);
    }

    #[test]
    fn migration_keeps_an_existing_file_token() {
        let dir = tempfile::tempdir().expect("temp dir");
        let primary = Arc::new(FileTokenStore::new(dir.path()));
        primary.set_refresh_token("frt_file").expect("write");
        let legacy = Arc::new(CountingStore::with_token("frt_legacy"));
        let store = MigratingTokenStore::new(primary.clone(), legacy.clone());

        assert_eq!(
            store.get_refresh_token().expect("read"),
            Some("frt_file".to_owned())
        );
        // The legacy store was never consulted and still holds its token.
        assert_eq!(legacy.reads(), 0);
        assert_eq!(
            legacy.get_refresh_token().expect("read"),
            Some("frt_legacy".to_owned())
        );
    }

    #[test]
    fn migration_treats_a_keychain_error_as_signed_out() {
        let dir = tempfile::tempdir().expect("temp dir");
        let primary = Arc::new(FileTokenStore::new(dir.path()));
        let store = MigratingTokenStore::new(primary, Arc::new(FailingStore));

        assert_eq!(store.get_refresh_token().expect("read"), None);
    }

    #[test]
    fn logout_removes_the_file_and_the_keychain_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let primary = Arc::new(FileTokenStore::new(dir.path()));
        primary.set_refresh_token("frt_file").expect("write");
        let legacy = Arc::new(CountingStore::with_token("frt_legacy"));
        let store = MigratingTokenStore::new(primary.clone(), legacy.clone());

        store.delete_refresh_token().expect("delete");
        assert_eq!(primary.get_refresh_token().expect("read"), None);
        assert_eq!(legacy.get_refresh_token().expect("read"), None);
    }
}
