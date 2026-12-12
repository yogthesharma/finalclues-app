//! Audio capture through the macOS `finalclues-audio-tap` helper sidecar.
//!
//! The helper (see `native/macos-audio-tap/`) writes 16 kHz mono PCM16
//! little-endian to stdout: system audio by default, or the microphone with
//! `--mic`. This module runs one helper per channel, cuts its stdout into
//! exact [`PCM_FRAME_BYTES`] frames and forwards them to the caller.
//!
//! Process spawning is hidden behind [`ProcessSpawner`] so tests can feed
//! bytes from an in-memory reader. On Windows the system spawner reports
//! [`AudioError::Unsupported`] until a native capture path exists.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;

/// Bytes in one PCM frame: 512 samples of 16-bit little-endian mono = 32 ms.
pub const PCM_FRAME_BYTES: usize = 1024;
/// Number of 16-bit samples in one frame.
pub const SAMPLES_PER_FRAME: usize = PCM_FRAME_BYTES / 2;
/// Channel byte for system audio (the other side of the call).
pub const CHANNEL_SYSTEM: u8 = 0;
/// Channel byte for the microphone.
pub const CHANNEL_MIC: u8 = 1;

/// One 32 ms PCM frame produced by the helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFrame {
    /// 0 = system audio, 1 = microphone.
    pub channel: u8,
    /// 512 samples of 16-bit little-endian mono PCM.
    pub pcm: [u8; PCM_FRAME_BYTES],
}

/// Options for [`AudioCapture::start`].
#[derive(Debug, Clone)]
pub struct AudioOptions {
    /// Spawn a second helper for the microphone (`--mic`).
    pub capture_mic: bool,
    /// Path to the built `finalclues-audio-tap` helper.
    pub helper_path: PathBuf,
}

/// Errors from audio capture.
#[derive(Debug, Error)]
pub enum AudioError {
    /// The helper binary does not exist.
    #[error("the audio helper was not found at {0}; build it with native/macos-audio-tap/build.sh")]
    HelperMissing(PathBuf),
    /// The helper process could not be started.
    #[error("could not start the audio helper: {0}")]
    Spawn(#[source] std::io::Error),
    /// macOS refused system audio or microphone access.
    #[error(
        "recording permission was denied (channel {channel}): {detail}. \
         macOS gives this permission to the app you started FinalClues from \
         ({owner}). Allow it in System Settings > Privacy & Security \
         (Microphone or Screen & System Audio Recording), then run `fclues restart`.",
        owner = crate::permission_owner()
    )]
    PermissionDenied {
        /// Channel that failed.
        channel: u8,
        /// Diagnostics written by the helper.
        detail: String,
    },
    /// The helper exited with a non-zero status other than the permission code.
    #[error("the audio helper for channel {channel} exited with code {code}: {stderr}")]
    HelperExited {
        /// Channel that failed.
        channel: u8,
        /// Process exit status.
        code: i32,
        /// Diagnostics written by the helper.
        stderr: String,
    },
    /// No native capture implementation is available on this platform.
    #[error("audio capture is not supported on this platform yet")]
    Unsupported,
    /// The helper did not expose the expected pipe.
    #[error("the audio helper did not provide a {0} pipe")]
    MissingPipe(&'static str),
}

/// A spawned helper process, abstracted so tests can supply fake pipes.
pub trait HelperProcess: Send {
    /// Take the helper's stdout once, for reading PCM.
    fn take_stdout(&mut self) -> Option<Box<dyn AsyncRead + Unpin + Send>>;
    /// Take the helper's stderr once, for diagnostics.
    fn take_stderr(&mut self) -> Option<Box<dyn AsyncRead + Unpin + Send>>;
    /// Kill the helper. Safe to call more than once.
    fn kill(&mut self);
    /// Return the exit status if the helper has exited already.
    fn try_wait(&mut self) -> Option<i32>;
}

/// Creates helper processes. Implemented by [`SystemSpawner`] and by test fakes.
pub trait ProcessSpawner: Send + Sync + 'static {
    /// Spawn `helper_path` with `args`, with stdout and stderr piped.
    fn spawn(
        &self,
        helper_path: &Path,
        args: &[String],
    ) -> Result<Box<dyn HelperProcess>, AudioError>;
}

/// Spawns the real sidecar process.
#[derive(Debug, Default)]
pub struct SystemSpawner;

impl ProcessSpawner for SystemSpawner {
    #[cfg(not(target_os = "windows"))]
    fn spawn(
        &self,
        helper_path: &Path,
        args: &[String],
    ) -> Result<Box<dyn HelperProcess>, AudioError> {
        if !helper_path.exists() {
            return Err(AudioError::HelperMissing(helper_path.to_path_buf()));
        }
        let mut command = tokio::process::Command::new(helper_path);
        command
            .args(args)
            // The helper stops when its stdin closes, so keep it open until
            // `kill` is called.
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let child = command.spawn().map_err(AudioError::Spawn)?;
        Ok(Box::new(TokioProcess {
            child,
            killed: false,
        }))
    }

    #[cfg(target_os = "windows")]
    fn spawn(
        &self,
        _helper_path: &Path,
        _args: &[String],
    ) -> Result<Box<dyn HelperProcess>, AudioError> {
        Err(AudioError::Unsupported)
    }
}

#[cfg(not(target_os = "windows"))]
struct TokioProcess {
    child: tokio::process::Child,
    killed: bool,
}

#[cfg(not(target_os = "windows"))]
impl HelperProcess for TokioProcess {
    fn take_stdout(&mut self) -> Option<Box<dyn AsyncRead + Unpin + Send>> {
        self.child
            .stdout
            .take()
            .map(|stdout| Box::new(stdout) as Box<dyn AsyncRead + Unpin + Send>)
    }

    fn take_stderr(&mut self) -> Option<Box<dyn AsyncRead + Unpin + Send>> {
        self.child
            .stderr
            .take()
            .map(|stderr| Box::new(stderr) as Box<dyn AsyncRead + Unpin + Send>)
    }

    fn kill(&mut self) {
        if !self.killed {
            self.killed = true;
            let _ = self.child.start_kill();
        }
    }

    fn try_wait(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            _ => None,
        }
    }
}

/// A running set of audio capture helpers.
pub struct AudioCapture {
    frames: Mutex<Option<mpsc::Receiver<AudioFrame>>>,
    errors: Mutex<Option<mpsc::Receiver<AudioError>>>,
    processes: Vec<Arc<Mutex<Box<dyn HelperProcess>>>>,
    /// Set by [`AudioCapture::stop`]; supervisors then treat a helper exit as
    /// deliberate and do not report it.
    stopping: Arc<AtomicBool>,
}

impl AudioCapture {
    /// Start capturing system audio, and the microphone when
    /// [`AudioOptions::capture_mic`] is set.
    pub fn start(options: AudioOptions) -> Result<Self, AudioError> {
        Self::start_with(options, Arc::new(SystemSpawner))
    }

    /// Like [`Self::start`] but with an injected [`ProcessSpawner`]. The
    /// helper path is passed through unchanged, so a fake spawner need not
    /// match a file on disk.
    pub fn start_with(
        options: AudioOptions,
        spawner: Arc<dyn ProcessSpawner>,
    ) -> Result<Self, AudioError> {
        Self::build(&options.helper_path, true, options.capture_mic, spawner)
    }

    /// Start microphone-only capture for dictation (channel 1).
    pub fn start_dictation(helper_path: impl Into<PathBuf>) -> Result<Self, AudioError> {
        Self::start_dictation_with(helper_path, Arc::new(SystemSpawner))
    }

    /// Like [`Self::start_dictation`] but with an injected [`ProcessSpawner`].
    pub fn start_dictation_with(
        helper_path: impl Into<PathBuf>,
        spawner: Arc<dyn ProcessSpawner>,
    ) -> Result<Self, AudioError> {
        Self::build(&helper_path.into(), false, true, spawner)
    }

    fn build(
        helper_path: &Path,
        system: bool,
        mic: bool,
        spawner: Arc<dyn ProcessSpawner>,
    ) -> Result<Self, AudioError> {
        let (frames_tx, frames_rx) = mpsc::channel(64);
        let (errors_tx, errors_rx) = mpsc::channel(16);
        let mut processes = Vec::new();
        let stopping = Arc::new(AtomicBool::new(false));

        if system {
            processes.push(Self::spawn_channel(
                CHANNEL_SYSTEM,
                helper_path,
                &[],
                &spawner,
                &frames_tx,
                &errors_tx,
                &stopping,
            )?);
        }
        if mic {
            processes.push(Self::spawn_channel(
                CHANNEL_MIC,
                helper_path,
                &["--mic".to_owned()],
                &spawner,
                &frames_tx,
                &errors_tx,
                &stopping,
            )?);
        }

        Ok(Self {
            frames: Mutex::new(Some(frames_rx)),
            errors: Mutex::new(Some(errors_rx)),
            processes,
            stopping,
        })
    }

    fn spawn_channel(
        channel: u8,
        helper_path: &Path,
        args: &[String],
        spawner: &Arc<dyn ProcessSpawner>,
        frames_tx: &mpsc::Sender<AudioFrame>,
        errors_tx: &mpsc::Sender<AudioError>,
        stopping: &Arc<AtomicBool>,
    ) -> Result<Arc<Mutex<Box<dyn HelperProcess>>>, AudioError> {
        let mut process = spawner.spawn(helper_path, args)?;
        let stdout = process
            .take_stdout()
            .ok_or(AudioError::MissingPipe("stdout"))?;
        let stderr = process.take_stderr();
        let process = Arc::new(Mutex::new(process));

        let frames_tx = frames_tx.clone();
        tokio::spawn(read_frames(channel, stdout, frames_tx));

        let errors_tx = errors_tx.clone();
        let supervisor = process.clone();
        let stopping = Arc::clone(stopping);
        tokio::spawn(supervise(channel, stderr, supervisor, errors_tx, stopping));

        Ok(process)
    }

    /// Take the receiver for decoded audio frames. Returns a closed channel if
    /// it has already been taken.
    pub fn frames(&self) -> mpsc::Receiver<AudioFrame> {
        self.take(&self.frames)
    }

    /// Take the receiver for asynchronous helper errors (permission, exit).
    /// Returns a closed channel if it has already been taken.
    pub fn errors(&self) -> mpsc::Receiver<AudioError> {
        self.take(&self.errors)
    }

    fn take<T>(&self, slot: &Mutex<Option<mpsc::Receiver<T>>>) -> mpsc::Receiver<T> {
        let mut guard = slot.lock().expect("audio receiver mutex is not poisoned");
        match guard.take() {
            Some(receiver) => receiver,
            None => mpsc::channel(1).1,
        }
    }

    /// Number of running helpers.
    pub fn helper_count(&self) -> usize {
        self.processes.len()
    }

    /// Kill the helpers. Frames already buffered can still be received.
    ///
    /// A helper terminated this way is deliberate, so its exit is not reported
    /// as [`AudioError::HelperExited`].
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        for process in &self.processes {
            if let Ok(mut guard) = process.lock() {
                guard.kill();
            }
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

impl std::fmt::Debug for AudioCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioCapture")
            .field("helpers", &self.processes.len())
            .finish_non_exhaustive()
    }
}

async fn read_frames(
    channel: u8,
    mut stdout: Box<dyn AsyncRead + Unpin + Send>,
    tx: mpsc::Sender<AudioFrame>,
) {
    let mut buffer = [0u8; PCM_FRAME_BYTES];
    // A trailing partial frame (EOF before 1024 bytes) is dropped.
    while stdout.read_exact(&mut buffer).await.is_ok() {
        if tx
            .send(AudioFrame {
                channel,
                pcm: buffer,
            })
            .await
            .is_err()
        {
            break;
        }
    }
}

async fn supervise(
    channel: u8,
    stderr: Option<Box<dyn AsyncRead + Unpin + Send>>,
    process: Arc<Mutex<Box<dyn HelperProcess>>>,
    tx: mpsc::Sender<AudioError>,
    stopping: Arc<AtomicBool>,
) {
    let detail = match stderr {
        Some(mut stderr) => {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text).await;
            text.trim().to_owned()
        }
        None => String::new(),
    };

    if let Some(code) = wait_for_exit(&process).await
        && code != 0
        // A helper we killed ourselves is not a failure.
        && !stopping.load(Ordering::SeqCst)
    {
        let error = if code == 2 {
            AudioError::PermissionDenied { channel, detail }
        } else {
            AudioError::HelperExited {
                channel,
                code,
                stderr: detail,
            }
        };
        let _ = tx.send(error).await;
    }
}

/// Poll for the process exit status for at most two seconds.
async fn wait_for_exit(process: &Arc<Mutex<Box<dyn HelperProcess>>>) -> Option<i32> {
    for _ in 0..200 {
        if let Ok(mut guard) = process.lock()
            && let Some(code) = guard.try_wait()
        {
            return Some(code);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll};

    use tokio::io::ReadBuf;
    use tokio::time::timeout;

    use super::*;

    /// An in-memory reader over a byte buffer.
    struct BytesReader {
        data: Vec<u8>,
        position: usize,
    }

    impl AsyncRead for BytesReader {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let remaining = &self.data[self.position..];
            let count = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..count]);
            self.position += count;
            Poll::Ready(Ok(()))
        }
    }

    struct FakeScript {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        exit_code: i32,
        /// When false, `try_wait` stays `None` until the process is killed.
        exit_on_wait: bool,
    }

    struct FakeProcess {
        stdout: Option<BytesReader>,
        stderr: Option<BytesReader>,
        exit_code: i32,
        exit_on_wait: bool,
        killed: bool,
        kills: Arc<AtomicUsize>,
    }

    impl HelperProcess for FakeProcess {
        fn take_stdout(&mut self) -> Option<Box<dyn AsyncRead + Unpin + Send>> {
            self.stdout
                .take()
                .map(|reader| Box::new(reader) as Box<dyn AsyncRead + Unpin + Send>)
        }

        fn take_stderr(&mut self) -> Option<Box<dyn AsyncRead + Unpin + Send>> {
            self.stderr
                .take()
                .map(|reader| Box::new(reader) as Box<dyn AsyncRead + Unpin + Send>)
        }

        fn kill(&mut self) {
            self.killed = true;
            self.kills.fetch_add(1, Ordering::SeqCst);
        }

        fn try_wait(&mut self) -> Option<i32> {
            if self.exit_on_wait || self.killed {
                Some(self.exit_code)
            } else {
                None
            }
        }
    }

    #[derive(Default)]
    struct FakeSpawner {
        scripts: Mutex<VecDeque<FakeScript>>,
        spawn_count: AtomicUsize,
        kills: Arc<AtomicUsize>,
    }

    impl FakeSpawner {
        fn with(scripts: Vec<FakeScript>) -> Self {
            Self {
                scripts: Mutex::new(scripts.into()),
                spawn_count: AtomicUsize::new(0),
                kills: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl ProcessSpawner for FakeSpawner {
        fn spawn(
            &self,
            _path: &Path,
            _args: &[String],
        ) -> Result<Box<dyn HelperProcess>, AudioError> {
            let mut scripts = self.scripts.lock().expect("scripts");
            let script = scripts.pop_front().ok_or(AudioError::Unsupported)?;
            self.spawn_count.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeProcess {
                stdout: Some(BytesReader {
                    data: script.stdout,
                    position: 0,
                }),
                stderr: Some(BytesReader {
                    data: script.stderr,
                    position: 0,
                }),
                exit_code: script.exit_code,
                exit_on_wait: script.exit_on_wait,
                killed: false,
                kills: self.kills.clone(),
            }))
        }
    }

    fn frame(byte: u8) -> Vec<u8> {
        vec![byte; PCM_FRAME_BYTES]
    }

    async fn collect_frames(
        receiver: &mut mpsc::Receiver<AudioFrame>,
        expected: usize,
    ) -> Vec<AudioFrame> {
        let mut frames = Vec::new();
        while frames.len() < expected {
            match timeout(Duration::from_secs(2), receiver.recv()).await {
                Ok(Some(frame)) => frames.push(frame),
                _ => break,
            }
        }
        frames
    }

    #[tokio::test]
    async fn reads_exact_frames_from_stdout() {
        let mut stdout = frame(0x11);
        stdout.extend(frame(0x22));
        // A trailing partial frame must be ignored.
        stdout.extend_from_slice(&[0x33; 10]);
        let spawner = Arc::new(FakeSpawner::with(vec![FakeScript {
            stdout,
            stderr: String::new().into_bytes(),
            exit_code: 0,
            exit_on_wait: true,
        }]));

        let capture = AudioCapture::start_with(
            AudioOptions {
                capture_mic: false,
                helper_path: PathBuf::from("/fake/helper"),
            },
            spawner,
        )
        .expect("start");
        // The fake helper path need not exist for an injected spawner.
        let mut frames = capture.frames();
        let collected = collect_frames(&mut frames, 2).await;
        assert_eq!(collected.len(), 2, "no partial frame is emitted");
        assert_eq!(collected[0].channel, CHANNEL_SYSTEM);
        assert_eq!(collected[0].pcm, [0x11; PCM_FRAME_BYTES]);
        assert_eq!(collected[1].pcm, [0x22; PCM_FRAME_BYTES]);
    }

    #[tokio::test]
    async fn capture_mic_spawns_a_second_helper_on_channel_one() {
        let mut mic = frame(0x44);
        let spawner = Arc::new(FakeSpawner::with(vec![
            FakeScript {
                stdout: frame(0x11),
                stderr: Vec::new(),
                exit_code: 0,
                exit_on_wait: true,
            },
            FakeScript {
                stdout: std::mem::take(&mut mic),
                stderr: Vec::new(),
                exit_code: 0,
                exit_on_wait: true,
            },
        ]));

        let capture = AudioCapture::start_with(
            AudioOptions {
                capture_mic: true,
                helper_path: PathBuf::from("/fake/helper"),
            },
            spawner.clone(),
        )
        .expect("start");
        assert_eq!(capture.helper_count(), 2);
        assert_eq!(spawner.spawn_count.load(Ordering::SeqCst), 2);

        let mut frames = capture.frames();
        let collected = collect_frames(&mut frames, 2).await;
        let channels: Vec<u8> = collected.iter().map(|f| f.channel).collect();
        assert!(channels.contains(&CHANNEL_SYSTEM));
        assert!(channels.contains(&CHANNEL_MIC));
    }

    #[tokio::test]
    async fn dictation_only_spawns_the_microphone() {
        let spawner = Arc::new(FakeSpawner::with(vec![FakeScript {
            stdout: frame(0x55),
            stderr: Vec::new(),
            exit_code: 0,
            exit_on_wait: true,
        }]));
        let capture =
            AudioCapture::start_dictation_with(PathBuf::from("/fake/helper"), spawner.clone())
                .expect("start");
        assert_eq!(capture.helper_count(), 1);

        let mut frames = capture.frames();
        let collected = collect_frames(&mut frames, 1).await;
        assert_eq!(collected[0].channel, CHANNEL_MIC);
    }

    #[tokio::test]
    async fn permission_exit_is_reported_as_a_typed_error() {
        let spawner = Arc::new(FakeSpawner::with(vec![FakeScript {
            stdout: Vec::new(),
            stderr: b"tap could not be created: permission denied".to_vec(),
            exit_code: 2,
            exit_on_wait: true,
        }]));
        let capture = AudioCapture::start_with(
            AudioOptions {
                capture_mic: false,
                helper_path: PathBuf::from("/fake/helper"),
            },
            spawner,
        )
        .expect("start");
        let mut errors = capture.errors();
        let error = timeout(Duration::from_secs(2), errors.recv())
            .await
            .expect("an error is reported")
            .expect("channel open");
        assert!(matches!(
            error,
            AudioError::PermissionDenied {
                channel: CHANNEL_SYSTEM,
                ..
            }
        ));
        assert!(error.to_string().contains("permission"));
    }

    #[tokio::test]
    async fn helper_exit_is_reported_with_the_stderr_detail() {
        let spawner = Arc::new(FakeSpawner::with(vec![FakeScript {
            stdout: Vec::new(),
            stderr: b"boom".to_vec(),
            exit_code: 7,
            exit_on_wait: true,
        }]));
        let capture = AudioCapture::start_with(
            AudioOptions {
                capture_mic: false,
                helper_path: PathBuf::from("/fake/helper"),
            },
            spawner,
        )
        .expect("start");
        let mut errors = capture.errors();
        let error = timeout(Duration::from_secs(2), errors.recv())
            .await
            .expect("an error is reported")
            .expect("channel open");
        match error {
            AudioError::HelperExited { code, stderr, .. } => {
                assert_eq!(code, 7);
                assert_eq!(stderr, "boom");
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[tokio::test]
    async fn a_deliberate_stop_does_not_report_a_helper_exit() {
        // A helper killed by stop() exits with a non-zero status, but that is
        // deliberate and must not surface as HelperExited.
        let spawner = Arc::new(FakeSpawner::with(vec![FakeScript {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_code: 137,
            exit_on_wait: false,
        }]));
        let capture = AudioCapture::start_with(
            AudioOptions {
                capture_mic: false,
                helper_path: PathBuf::from("/fake/helper"),
            },
            spawner,
        )
        .expect("start");
        let mut errors = capture.errors();
        capture.stop();
        let outcome = timeout(Duration::from_millis(300), errors.recv()).await;
        match outcome {
            // The supervisor ends without reporting anything, closing the
            // channel; or it is still polling. Either way, no error appears.
            Ok(None) | Err(_) => {}
            Ok(Some(error)) => panic!("stop() must not report an error: {error}"),
        }
    }

    #[tokio::test]
    async fn stop_kills_every_helper() {
        let spawner = Arc::new(FakeSpawner::with(vec![
            FakeScript {
                stdout: Vec::new(),
                stderr: Vec::new(),
                exit_code: 0,
                exit_on_wait: true,
            },
            FakeScript {
                stdout: Vec::new(),
                stderr: Vec::new(),
                exit_code: 0,
                exit_on_wait: true,
            },
        ]));
        let capture = AudioCapture::start_with(
            AudioOptions {
                capture_mic: true,
                helper_path: PathBuf::from("/fake/helper"),
            },
            spawner.clone(),
        )
        .expect("start");
        capture.stop();
        assert_eq!(spawner.kills.load(Ordering::SeqCst), 2);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn missing_helper_is_reported_before_spawning() {
        let error = AudioCapture::start(AudioOptions {
            capture_mic: true,
            helper_path: PathBuf::from("/definitely/not/here/finalclues-audio-tap"),
        })
        .expect_err("must fail");
        assert!(matches!(error, AudioError::HelperMissing(_)));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_start_is_unsupported() {
        let error = AudioCapture::start(AudioOptions {
            capture_mic: true,
            helper_path: PathBuf::from("C:/finalclues-audio-tap.exe"),
        })
        .expect_err("must fail");
        assert!(matches!(error, AudioError::Unsupported));
    }
}
