//! Audio and screen capture plus the workspace scanner for FinalClues.
//!
//! - [`audio`] runs the macOS `macos-audio-tap` sidecar and produces 32 ms
//!   PCM frames for system audio and the microphone.
//! - [`screenshot`] captures the monitor under the mouse and PNG-encodes it.
//! - [`workspace`] implements the `workspace.sync` scanning rules from C3.

pub mod audio;
mod input;
pub mod meeting;
pub mod permissions;
pub mod project_detect;
pub mod screenshot;
pub mod workspace;

pub use audio::{
    AudioCapture, AudioError, AudioFrame, AudioOptions, CHANNEL_MIC, CHANNEL_SYSTEM,
    PCM_FRAME_BYTES, ProcessSpawner, SAMPLES_PER_FRAME, SystemSpawner,
};
pub use project_detect::{CandidateSource, EditorWindow, ProjectCandidate};
pub use screenshot::{
    CaptureError, MAX_LONGEST_SIDE, Screenshot, ScreenshotOptions, THUMB_HEIGHT, THUMB_WIDTH,
    Thumbnail, capture_screenshot, capture_thumbnail, mean_absolute_difference,
};
pub use workspace::{
    MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES, SECRET_DIRS, SKIP_DIRS, SOURCE_EXTENSIONS,
    SOURCE_NAMES, ScanError, WorkspaceDelta, WorkspaceFile, WorkspaceScanner,
};

pub use input::seconds_since_input;

/// The human name of the app macOS asks about for capture permissions (the
/// terminal app FinalClues was started from), or "your terminal app" when it
/// cannot be determined. Used in capture error messages.
pub(crate) fn permission_owner() -> String {
    foxai_core::platform::permission_owner_name().unwrap_or_else(|| "your terminal app".to_owned())
}
