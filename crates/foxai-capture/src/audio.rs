//! Audio capture, producing 16 kHz mono PCM16 little-endian frames.
//!
//! On macOS the samples come from the `finalclues-audio-tap` helper sidecar
//! (see `native/macos-audio-tap/`), which writes 16 kHz mono PCM16
//! little-endian to stdout: system audio by default, or the microphone with
//! `--mic`. This module runs one helper per channel, cuts its stdout into
//! exact [`PCM_FRAME_BYTES`] frames and forwards them to the caller.
//!
//! On Windows there is no helper binary: [`SystemSpawner`] starts an
//! in-process WASAPI capture instead. System audio uses loopback on the
//! default render device; the microphone uses the default capture device when
//! the args contain `--mic`. Whatever the device mix format is (often 48 kHz
//! float stereo) is downmixed to mono, linearly resampled to 16 kHz and
//! encoded as i16 LE, so the rest of the pipeline sees the same byte stream.
//!
//! Process spawning is hidden behind [`ProcessSpawner`] so tests can feed
//! bytes from an in-memory reader.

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
        args: &[String],
    ) -> Result<Box<dyn HelperProcess>, AudioError> {
        // Windows needs no helper binary: capture runs in-process through
        // WASAPI. The macOS `HelperMissing` check is deliberately skipped.
        let is_mic = args.iter().any(|arg| arg == "--mic");
        Ok(Box::new(windows::WindowsProcess::new(is_mic)))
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

/// In-process WASAPI capture for Windows.
///
/// [`SystemSpawner`] starts one of these per channel and hands its two channel
/// readers to the same frame-cutting and supervision code the macOS helper
/// uses, so the rest of the crate is unchanged. The capture thread owns every
/// WASAPI object (they are `!Send`); only channels and atomics cross the
/// thread boundary.
#[cfg(target_os = "windows")]
mod windows {
    use std::collections::VecDeque;
    use std::io;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::task::{Context, Poll};

    use tokio::io::{AsyncRead, ReadBuf};
    use tokio::sync::mpsc;
    use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, initialize_mta};

    use super::{HelperProcess, PCM_FRAME_BYTES};

    /// Sample rate both channels are converted to, matching the macOS helper.
    const OUT_RATE: u32 = 16_000;

    /// An [`AsyncRead`] over chunks pushed onto a Tokio channel. Returns EOF
    /// once every sender is dropped.
    struct ChannelReader {
        rx: mpsc::Receiver<Vec<u8>>,
        current: Vec<u8>,
        offset: usize,
    }

    impl ChannelReader {
        fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
            Self {
                rx,
                current: Vec::new(),
                offset: 0,
            }
        }
    }

    impl AsyncRead for ChannelReader {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            loop {
                if self.offset < self.current.len() {
                    let count = (self.current.len() - self.offset).min(buf.remaining());
                    buf.put_slice(&self.current[self.offset..self.offset + count]);
                    self.offset += count;
                    return Poll::Ready(Ok(()));
                }
                match self.rx.poll_recv(cx) {
                    Poll::Ready(Some(chunk)) => {
                        self.current = chunk;
                        self.offset = 0;
                    }
                    // Every sender is gone: the capture thread finished.
                    Poll::Ready(None) => return Poll::Ready(Ok(())),
                    Poll::Pending => return Poll::Pending,
                }
            }
        }
    }

    /// The mix format of the capture device, reduced to what decoding needs.
    struct Decoder {
        sample_type: SampleType,
        sample_bytes: usize,
        valid_bits: usize,
        channels: usize,
    }

    impl Decoder {
        /// Decode interleaved device samples into mono `f32` in `[-1.0, 1.0]`,
        /// by averaging the channels (a plain downmix).
        fn decode(&self, bytes: &[u8], out: &mut Vec<f32>) {
            let frame_bytes = self.sample_bytes * self.channels;
            if frame_bytes == 0 {
                return;
            }
            for frame in bytes.chunks_exact(frame_bytes) {
                let mut sum = 0.0f32;
                for channel in 0..self.channels {
                    let start = channel * self.sample_bytes;
                    sum += self.sample(&frame[start..start + self.sample_bytes]);
                }
                out.push(sum / self.channels as f32);
            }
        }

        /// One sample of the device format as `f32` in `[-1.0, 1.0]`.
        fn sample(&self, bytes: &[u8]) -> f32 {
            match self.sample_type {
                SampleType::Float => match (self.sample_bytes, bytes) {
                    (4, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
                    (8, [a, b, c, d, e, f, g, h]) => {
                        f64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h]) as f32
                    }
                    _ => 0.0,
                },
                SampleType::Int => {
                    // Signed, little-endian, left-justified in `sample_bytes`
                    // with `valid_bits` significant bits, scaled to `[-1, 1)`.
                    let scale = (1i64 << (self.valid_bits.max(1) - 1)) as f32;
                    let raw: i32 = match (self.sample_bytes, bytes) {
                        (1, [a]) => i32::from(*a as i8),
                        (2, [a, b]) => i32::from(i16::from_le_bytes([*a, *b])),
                        (3, [a, b, c]) => {
                            let raw = i32::from_le_bytes([*a, *b, *c, 0]);
                            (raw << 8) >> 8
                        }
                        (4, [a, b, c, d]) => i32::from_le_bytes([*a, *b, *c, *d]),
                        _ => 0,
                    };
                    // For 24-in-32 or padded formats the sample is already
                    // left-justified, so only shift when there are spare bits.
                    let shift = (self.sample_bytes * 8).saturating_sub(self.valid_bits);
                    (raw >> shift) as f32 / scale
                }
            }
        }
    }

    /// A drift-free linear-interpolation resampler from the device rate to
    /// [`OUT_RATE`], appending i16 LE bytes to the output.
    struct Resampler {
        /// Input samples consumed per output sample (`input / output`).
        step: f64,
        samples: VecDeque<f32>,
        /// Fractional index in `samples` of the next output sample.
        position: f64,
    }

    impl Resampler {
        fn new(input_rate: u32) -> Self {
            let step = if input_rate == 0 {
                1.0
            } else {
                f64::from(input_rate) / f64::from(OUT_RATE)
            };
            Self {
                step,
                samples: VecDeque::new(),
                position: 0.0,
            }
        }

        fn push(&mut self, mono: &[f32], out: &mut Vec<u8>) {
            self.samples.extend(mono.iter().copied());
            while (self.position as usize) + 1 < self.samples.len() {
                let index = self.position as usize;
                let fraction = (self.position - index as f64) as f32;
                let first = self.samples[index];
                let second = self.samples[index + 1];
                let value = first + (second - first) * fraction;
                let sample = (value.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                out.extend_from_slice(&sample.to_le_bytes());
                self.position += self.step;
            }
            // Bound memory: drop samples already consumed for good.
            let consumed = self.position as usize;
            if consumed > 4096 {
                self.samples.drain(..consumed);
                self.position -= consumed as f64;
            }
        }
    }

    /// A running in-process capture, exposed as a [`HelperProcess`].
    pub(super) struct WindowsProcess {
        stdout: Option<ChannelReader>,
        stderr: Option<ChannelReader>,
        stop: Arc<super::AtomicBool>,
        exit: Arc<AtomicI32>,
        killed: bool,
    }

    impl WindowsProcess {
        /// Start capturing `is_mic` (microphone) or system audio.
        pub(super) fn new(is_mic: bool) -> Self {
            let (data_tx, data_rx) = mpsc::channel::<Vec<u8>>(32);
            let (error_tx, error_rx) = mpsc::channel::<Vec<u8>>(4);
            let stop = Arc::new(super::AtomicBool::new(false));
            let exit = Arc::new(AtomicI32::new(-1));
            let thread_stop = Arc::clone(&stop);
            let thread_exit = Arc::clone(&exit);

            // `spawn` on a thread never fails in practice; if it somehow does,
            // the readers see immediate EOF and the supervisor reports a
            // clean exit, which is the honest outcome.
            let spawned = std::thread::Builder::new()
                .name(if is_mic {
                    "finalclues-capture-mic".to_owned()
                } else {
                    "finalclues-capture-system".to_owned()
                })
                .spawn(move || {
                    match capture_loop(is_mic, &thread_stop, &data_tx) {
                        Ok(()) => thread_exit.store(0, Ordering::SeqCst),
                        Err(detail) => {
                            let _ = error_tx.try_send(detail.into_bytes());
                            thread_exit.store(1, Ordering::SeqCst);
                        }
                    }
                    // Dropping `data_tx` and `error_tx` closes the readers.
                });
            if spawned.is_err() {
                exit.store(1, Ordering::SeqCst);
            }

            Self {
                stdout: Some(ChannelReader::new(data_rx)),
                stderr: Some(ChannelReader::new(error_rx)),
                stop,
                exit,
                killed: false,
            }
        }
    }

    impl HelperProcess for WindowsProcess {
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
            if !self.killed {
                self.killed = true;
                // The capture thread polls this and stops within one event
                // timeout (200 ms at most).
                self.stop.store(true, Ordering::SeqCst);
            }
        }

        fn try_wait(&mut self) -> Option<i32> {
            let code = self.exit.load(Ordering::SeqCst);
            (code >= 0).then_some(code)
        }
    }

    impl Drop for WindowsProcess {
        fn drop(&mut self) {
            // Stop the capture thread even if the caller forgot `kill`.
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    /// The capture thread: open the device, then decode/resample in a loop
    /// until `stop` is set or the device fails.
    fn capture_loop(
        is_mic: bool,
        stop: &super::AtomicBool,
        data_tx: &mpsc::Sender<Vec<u8>>,
    ) -> Result<(), String> {
        // WASAPI needs COM on this thread. `initialize_mta` is idempotent
        // enough to ignore its result (it returns S_FALSE when already done).
        let _ = initialize_mta();

        let enumerator =
            DeviceEnumerator::new().map_err(|err| format!("no audio devices: {err}"))?;
        // System audio is loopback from the default render (playback) device;
        // the microphone is the default capture device.
        let device_direction = if is_mic {
            Direction::Capture
        } else {
            Direction::Render
        };
        let device = enumerator
            .get_default_device(device_direction)
            .map_err(|err| format!("no default audio device: {err}"))?;
        let mut client = device
            .get_iaudioclient()
            .map_err(|err| format!("could not open the audio device: {err}"))?;

        let format = client
            .get_mixformat()
            .map_err(|err| format!("could not read the device format: {err}"))?;
        let (_default_period, min_period) = client
            .get_device_period()
            .map_err(|err| format!("could not read the device period: {err}"))?;

        // Loopback capture initialises the render device in the capture
        // direction; a real capture device uses Capture for both. The desired
        // format is the device's own mix format, so no format conversion is
        // requested (and loopback does not allow it).
        let stream_direction = Direction::Capture;
        let mode = StreamMode::EventsShared {
            autoconvert: false,
            buffer_duration_hns: min_period.max(1),
        };
        client
            .initialize_client(&format, stream_direction, mode, None)
            .map_err(|err| format!("could not start the audio stream: {err}"))?;

        let event = client
            .set_get_eventhandle()
            .map_err(|err| format!("could not create the audio event: {err}"))?;
        let capture = client
            .get_audiocaptureclient()
            .map_err(|err| format!("could not read from the device: {err}"))?;

        let block_align = format.get_blockalign() as usize;
        if block_align == 0 {
            return Err("the audio device reported a zero frame size".to_owned());
        }
        let channels = usize::from(format.get_nchannels().max(1));
        let sample_rate = format.get_samplespersec();
        let sample_type = format
            .get_subformat()
            .map_err(|err| format!("unsupported device format: {err}"))?;
        let bits = usize::from(format.get_bitspersample()).max(8);
        let valid_bits = usize::from(format.get_validbitspersample());
        let valid_bits = if valid_bits == 0 { bits } else { valid_bits };
        let decoder = Decoder {
            sample_type,
            sample_bytes: bits / 8,
            valid_bits,
            channels,
        };
        let mut resampler = Resampler::new(sample_rate);

        client
            .start_stream()
            .map_err(|err| format!("could not start the audio stream: {err}"))?;

        let buffer_frames = client.get_buffer_size().unwrap_or(4096).max(1) as usize;
        let mut raw = vec![0u8; buffer_frames * block_align];
        let mut mono: Vec<f32> = Vec::with_capacity(buffer_frames * channels);
        let mut out: Vec<u8> = Vec::with_capacity(PCM_FRAME_BYTES * 4);

        let result = capture_until_stopped(
            stop,
            &capture,
            &event,
            &decoder,
            block_align,
            &mut resampler,
            &mut raw,
            &mut mono,
            &mut out,
            data_tx,
        );

        let _ = client.stop_stream();
        result
    }

    /// The inner loop, kept separate so the device stays owned by the caller
    /// and is stopped even when the loop returns an error.
    #[allow(clippy::too_many_arguments)]
    fn capture_until_stopped(
        stop: &super::AtomicBool,
        capture: &wasapi::AudioCaptureClient,
        event: &wasapi::Handle,
        decoder: &Decoder,
        block_align: usize,
        resampler: &mut Resampler,
        raw: &mut Vec<u8>,
        mono: &mut Vec<f32>,
        out: &mut Vec<u8>,
        data_tx: &mpsc::Sender<Vec<u8>>,
    ) -> Result<(), String> {
        while !stop.load(Ordering::SeqCst) {
            let frames = match capture.get_next_packet_size() {
                Ok(Some(frames)) => frames,
                Ok(None) => 0,
                Err(err) => return Err(format!("could not read audio: {err}")),
            };
            if frames == 0 {
                // A timeout only means the device has nothing new (silence).
                let _ = event.wait_for_event(200);
                continue;
            }
            // `read_from_device` needs a slice big enough for the whole
            // packet, and the packet size can exceed the nominal buffer.
            let packet_bytes = frames as usize * block_align;
            if raw.len() < packet_bytes {
                raw.resize(packet_bytes, 0);
            }
            match capture.read_from_device(raw) {
                Ok((frames_read, _info)) => {
                    let count = frames_read as usize * block_align;
                    mono.clear();
                    decoder.decode(&raw[..count], mono);
                    out.clear();
                    resampler.push(mono, out);
                    if !out.is_empty() {
                        // Drop frames rather than block the capture thread when
                        // the consumer is behind; audio is real time.
                        let _ = data_tx.try_send(out.clone());
                    }
                }
                Err(err) => return Err(format!("could not read audio: {err}")),
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn resampler_is_identity_at_sixteen_khz() {
            let mut resampler = Resampler::new(16_000);
            let input: Vec<f32> = (0..64).map(|i| (i as f32 / 64.0) - 0.5).collect();
            let mut out = Vec::new();
            resampler.push(&input, &mut out);
            // The first two samples seed the interpolation, so one sample
            // fewer comes out than goes in.
            assert_eq!(out.len(), (input.len() - 1) * 2);
        }

        #[test]
        fn resampler_halves_the_length_at_thirty_two_khz() {
            let mut resampler = Resampler::new(32_000);
            let input = vec![0.5f32; 1024];
            let mut out = Vec::new();
            resampler.push(&input, &mut out);
            let produced = out.len() / 2;
            assert!(
                produced.abs_diff(512) <= 2,
                "expected about 512 mono samples, got {produced}"
            );
            for pair in out.as_chunks::<2>().0 {
                let value = i16::from_le_bytes(*pair);
                assert!((16383..=16384).contains(&value), "got {value}");
            }
        }

        #[test]
        fn decoder_downmixes_stereo_float() {
            let decoder = Decoder {
                sample_type: SampleType::Float,
                sample_bytes: 4,
                valid_bits: 32,
                channels: 2,
            };
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&0.5f32.to_le_bytes());
            bytes.extend_from_slice(&(-0.5f32).to_le_bytes());
            let mut out = Vec::new();
            decoder.decode(&bytes, &mut out);
            assert_eq!(out.len(), 1);
            assert!(out[0].abs() < 1e-6);
        }

        #[test]
        fn decoder_scales_sixteen_bit_int() {
            let decoder = Decoder {
                sample_type: SampleType::Int,
                sample_bytes: 2,
                valid_bits: 16,
                channels: 1,
            };
            let mut out = Vec::new();
            decoder.decode(&32767i16.to_le_bytes(), &mut out);
            assert_eq!(out.len(), 1);
            assert!((out[0] - 1.0).abs() < 1e-3);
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
    fn windows_start_does_not_need_a_helper_binary() {
        // The in-process capture ignores the (nonexistent) helper path instead
        // of failing with HelperMissing.
        let mut process = SystemSpawner
            .spawn(
                Path::new("C:/definitely/not/here/finalclues-audio-tap.exe"),
                &[],
            )
            .expect("in-process capture always spawns");
        assert!(process.take_stdout().is_some());
        process.kill();
    }
}
