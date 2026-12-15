//! Click-through everywhere except the overlay's controls.
//!
//! A window either takes the mouse or ignores it, so a small loop watches the
//! cursor and takes the mouse only while it is over a region the page marked as
//! clickable. The same loop reports whether the user is busy elsewhere (moving
//! the mouse or typing), which makes the panel more solid.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter as _, Manager as _};

use crate::overlay::OverlayStore;
use crate::windows::OVERLAY;

/// Seconds without input after which the panel rests.
const REST_AFTER: f64 = 1.5;

static REGIONS: Mutex<Vec<[f64; 4]>> = Mutex::new(Vec::new());
static DRAGGED: AtomicBool = AtomicBool::new(false);

/// Replace the clickable regions, `[x, y, width, height]` in page pixels.
pub fn set_regions(regions: Vec<[f64; 4]>) {
    *REGIONS.lock().expect("regions mutex is not poisoned") = regions;
}

/// True once the user has moved the overlay, so showing it keeps that place.
pub fn was_dragged() -> bool {
    DRAGGED.load(Ordering::Relaxed)
}

/// Start a native window drag (the header was pressed).
pub fn start_drag(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        DRAGGED.store(true, Ordering::Relaxed);
        if let Err(error) = window.start_dragging() {
            tracing::debug!(error = %error, "could not drag the overlay");
        }
    }
}

fn inside(regions: &[[f64; 4]], x: f64, y: f64) -> bool {
    regions.iter().any(|[left, top, width, height]| {
        x >= *left && x <= left + width && y >= *top && y <= top + height
    })
}

fn cursor_over_control(app: &AppHandle) -> Option<bool> {
    let window = app.get_webview_window(OVERLAY)?;
    let cursor = app.cursor_position().ok()?;
    let origin = window.outer_position().ok()?;
    let scale = window.scale_factor().ok()?;
    let regions = REGIONS.lock().expect("regions mutex is not poisoned");
    Some(inside(
        &regions,
        (cursor.x - f64::from(origin.x)) / scale,
        (cursor.y - f64::from(origin.y)) / scale,
    ))
}

/// Watch the cursor and the user's activity until the app exits.
pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        let mut ignoring = None;
        let mut active = false;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let Some(window) = app.get_webview_window(OVERLAY) else {
                continue;
            };
            if !window.is_visible().unwrap_or(false) {
                continue;
            }
            let stealth = app
                .try_state::<std::sync::Arc<OverlayStore>>()
                .is_some_and(|store| store.click_through());
            // Only the live meeting fades with activity.
            let live = app
                .try_state::<std::sync::Arc<OverlayStore>>()
                .is_some_and(|store| store.is_live_meeting());
            // Stealth mode hands the live panel back to the app behind it.
            // Otherwise the mouse is taken only over the regions the page
            // marked: the panel's own bounds are one of them, so its blank
            // space still drags, while the transparent margin the window keeps
            // around an animating panel stays click-through.
            let wanted = if live && stealth {
                true
            } else {
                !cursor_over_control(&app).unwrap_or(false)
            };
            if ignoring != Some(wanted) && window.set_ignore_cursor_events(wanted).is_ok() {
                ignoring = Some(wanted);
            }

            if live {
                // Focused means the user is naming a folder: do not fade.
                let typing_here = window.is_focused().unwrap_or(false);
                let busy = !typing_here && foxai_capture::seconds_since_input() < REST_AFTER;
                if busy != active {
                    active = busy;
                    let _ = window.emit("overlay-activity", json!({ "active": busy }));
                }
            } else if active {
                active = false;
                let _ = window.emit("overlay-activity", json!({ "active": false }));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marked_regions_take_the_mouse() {
        let regions = [[10.0, 10.0, 20.0, 20.0]];
        assert!(inside(&regions, 15.0, 30.0));
        assert!(!inside(&regions, 31.0, 15.0));
        assert!(!inside(&[], 15.0, 15.0));
    }
}
