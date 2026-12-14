//! Screen capture with the `xcap` crate.
//!
//! Captures the monitor under the mouse cursor (falling back to the primary
//! monitor), downscales it so the longest side is at most
//! [`ScreenshotOptions::max_longest_side`], and PNG-encodes the result.

use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbaImage, imageops::FilterType};
use mouse_position::mouse_position::Mouse;
use thiserror::Error;
use xcap::Monitor;

/// Default longest side for a captured screenshot.
pub const MAX_LONGEST_SIDE: u32 = 1920;

/// Width of the on-device change-detection thumbnail (C14 §6).
pub const THUMB_WIDTH: u32 = 64;
/// Height of the on-device change-detection thumbnail (C14 §6).
pub const THUMB_HEIGHT: u32 = 40;

/// A tiny grayscale frame used only to score screen changes on-device.
///
/// The pixels never leave the machine; only the score decides whether a real
/// screenshot is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    /// Row-major luminance bytes (`width * height`).
    pub pixels: Vec<u8>,
    /// Thumbnail width.
    pub width: u32,
    /// Thumbnail height.
    pub height: u32,
}

/// Options for [`capture_screenshot`].
#[derive(Debug, Clone, Copy)]
pub struct ScreenshotOptions {
    /// Longest side of the encoded PNG, in pixels. Aspect ratio is kept.
    pub max_longest_side: u32,
}

impl Default for ScreenshotOptions {
    fn default() -> Self {
        Self {
            max_longest_side: MAX_LONGEST_SIDE,
        }
    }
}

/// A PNG-encoded screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screenshot {
    /// Encoded PNG bytes.
    pub png: Vec<u8>,
    /// Width of the encoded image.
    pub width: u32,
    /// Height of the encoded image.
    pub height: u32,
}

/// Errors from screen capture.
#[derive(Debug, Error)]
pub enum CaptureError {
    /// No monitor could be found.
    #[error("no monitor is available to capture")]
    NoMonitor,
    /// Screen capture failed for a reason other than permissions.
    #[error("could not capture the screen: {0}")]
    Capture(String),
    /// macOS denied Screen Recording permission.
    #[error(
        "screen recording permission was denied: {detail}. \
         macOS gives this permission to the app you started FinalClues from \
         ({owner}). Allow it in System Settings > Privacy & Security > \
         Screen Recording, then run `fclues restart`.",
        owner = crate::permission_owner()
    )]
    PermissionDenied {
        /// Diagnostics from the capture backend.
        detail: String,
    },
    /// The captured image could not be encoded as PNG.
    #[error("could not encode the screenshot as PNG: {0}")]
    Encode(String),
}

/// Capture the monitor under the mouse cursor, fall back to the primary
/// monitor, downscale and PNG-encode it.
pub fn capture_screenshot(options: ScreenshotOptions) -> Result<Screenshot, CaptureError> {
    let monitor = select_monitor()?;
    let image = monitor.capture_image().map_err(map_capture_error)?;
    encode(image, options.max_longest_side)
}

/// Capture a 64×40 grayscale thumbnail of the monitor under the mouse (C14 §6).
///
/// This is the on-device change detector: the frame is downscaled before it is
/// ever compared, and it is never sent anywhere.
pub fn capture_thumbnail() -> Result<Thumbnail, CaptureError> {
    let monitor = select_monitor()?;
    let image = monitor.capture_image().map_err(map_capture_error)?;
    thumbnail_from_image(image)
}

/// Downscale `image` to [`THUMB_WIDTH`]×[`THUMB_HEIGHT`] grayscale.
fn thumbnail_from_image(image: RgbaImage) -> Result<Thumbnail, CaptureError> {
    let dynamic = DynamicImage::ImageRgba8(image).resize_exact(
        THUMB_WIDTH,
        THUMB_HEIGHT,
        FilterType::Triangle,
    );
    let luma = dynamic.to_luma8();
    Ok(Thumbnail {
        width: luma.width(),
        height: luma.height(),
        pixels: luma.into_raw(),
    })
}

/// The mean absolute difference of two equally sized grayscale frames.
///
/// `0.0` is identical; `255.0` is black against white. Frames of different
/// sizes score `255.0` so a resolution change always counts as a change.
pub fn mean_absolute_difference(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 255.0;
    }
    let total: u64 = a
        .iter()
        .zip(b)
        .map(|(left, right)| u64::from(left.abs_diff(*right)))
        .sum();
    total as f64 / a.len() as f64
}

/// The monitor under the mouse cursor, or the primary monitor.
fn select_monitor() -> Result<Monitor, CaptureError> {
    if let Mouse::Position { x, y } = Mouse::get_mouse_position()
        && let Ok(monitor) = Monitor::from_point(x, y)
    {
        return Ok(monitor);
    }
    primary_monitor()
}

fn primary_monitor() -> Result<Monitor, CaptureError> {
    let monitors = Monitor::all().map_err(|_| CaptureError::NoMonitor)?;
    let mut fallback = None;
    for monitor in monitors {
        if monitor.is_primary().unwrap_or(false) {
            return Ok(monitor);
        }
        if fallback.is_none() {
            fallback = Some(monitor);
        }
    }
    fallback.ok_or(CaptureError::NoMonitor)
}

/// Downscale so the longest side is at most `max_longest_side` and encode.
fn encode(image: RgbaImage, max_longest_side: u32) -> Result<Screenshot, CaptureError> {
    let max_longest_side = max_longest_side.max(1);
    let (width, height) = (image.width(), image.height());
    let dynamic = DynamicImage::ImageRgba8(image);
    let dynamic = if width.max(height) > max_longest_side {
        let scale = f64::from(max_longest_side) / f64::from(width.max(height));
        let new_width = ((f64::from(width) * scale).round() as u32).max(1);
        let new_height = ((f64::from(height) * scale).round() as u32).max(1);
        dynamic.resize_exact(new_width, new_height, FilterType::Lanczos3)
    } else {
        dynamic
    };

    let width = dynamic.width();
    let height = dynamic.height();
    let mut png = Vec::new();
    dynamic
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|err| CaptureError::Encode(err.to_string()))?;
    Ok(Screenshot { png, width, height })
}

fn map_capture_error(error: xcap::XCapError) -> CaptureError {
    let detail = error.to_string();
    #[cfg(target_os = "macos")]
    let screen_recording_allowed = screen_recording_allowed();
    #[cfg(not(target_os = "macos"))]
    let screen_recording_allowed = !looks_like_permission_error(&detail);
    classify_capture_failure(detail, screen_recording_allowed)
}

/// True when macOS says FinalClues may record the screen. When it is false, a
/// failed capture is a permission problem; when it is true, the failure is
/// something else and must be reported as-is.
#[cfg(target_os = "macos")]
fn screen_recording_allowed() -> bool {
    objc2_core_graphics::CGPreflightScreenCaptureAccess()
}

#[cfg(not(target_os = "macos"))]
fn looks_like_permission_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("permission") || lower.contains("denied") || lower.contains("not granted")
}

fn classify_capture_failure(detail: String, screen_recording_allowed: bool) -> CaptureError {
    if screen_recording_allowed {
        CaptureError::Capture(detail)
    } else {
        CaptureError::PermissionDenied { detail }
    }
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    fn solid(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_pixel(width, height, Rgba([10, 20, 30, 255]))
    }

    #[test]
    fn large_images_are_downscaled_keeping_aspect() {
        let shot = encode(solid(3840, 2160), 1920).expect("encode");
        assert_eq!(shot.width, 1920);
        assert_eq!(shot.height, 1080);
        assert_eq!(&shot.png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(!shot.png.is_empty());
    }

    #[test]
    fn portrait_images_limit_the_height() {
        let shot = encode(solid(2160, 3840), 1920).expect("encode");
        assert_eq!(shot.height, 1920);
        assert_eq!(shot.width, 1080);
    }

    #[test]
    fn small_images_are_kept_as_is() {
        let shot = encode(solid(800, 600), 1920).expect("encode");
        assert_eq!(shot.width, 800);
        assert_eq!(shot.height, 600);
    }

    #[test]
    fn capture_failures_are_permission_denied_only_without_access() {
        assert!(matches!(
            classify_capture_failure("permission denied".to_owned(), false),
            CaptureError::PermissionDenied { .. }
        ));
        match classify_capture_failure("backend exploded".to_owned(), true) {
            CaptureError::Capture(message) => assert_eq!(message, "backend exploded"),
            other => panic!("expected the real error, got {other}"),
        }
    }

    #[test]
    fn zero_max_edge_still_produces_a_valid_image() {
        let shot = encode(solid(100, 50), 0).expect("encode");
        assert_eq!(shot.width, 1);
        assert_eq!(shot.height, 1);
        assert!(!shot.png.is_empty());
    }

    #[test]
    fn thumbnails_are_tiny_grayscale_frames() {
        let thumb = thumbnail_from_image(solid(1920, 1080)).expect("thumbnail");
        assert_eq!(thumb.width, THUMB_WIDTH);
        assert_eq!(thumb.height, THUMB_HEIGHT);
        assert_eq!(
            thumb.pixels.len(),
            (THUMB_WIDTH * THUMB_HEIGHT) as usize,
            "one luminance byte per pixel"
        );
        // A solid color stays uniform after downscaling.
        assert!(thumb.pixels.iter().all(|value| *value == thumb.pixels[0]));
    }

    #[test]
    fn change_scores_are_mean_absolute_differences() {
        assert_eq!(mean_absolute_difference(&[], &[]), 255.0);
        assert_eq!(mean_absolute_difference(&[0, 0], &[0, 0]), 0.0);
        assert_eq!(mean_absolute_difference(&[0, 0], &[10, 20]), 15.0);
        assert_eq!(mean_absolute_difference(&[255], &[0]), 255.0);
        // Different sizes always count as a full change.
        assert_eq!(mean_absolute_difference(&[1, 2, 3], &[1, 2]), 255.0);
    }
}
