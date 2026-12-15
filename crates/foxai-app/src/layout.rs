//! Pure placement and sizing maths for the FinalClues overlay.
//!
//! Ported from the legacy Electron `managers/panel-layout.js` and the
//! positioning code in `managers/window.manager.js`. Nothing here touches a
//! windowing system, so the arithmetic is unit tested directly.
//!
//! The two-panel Electron layout (a left context panel and a right say panel)
//! and the separate diagram window collapse into ONE overlay window, placed
//! horizontally centred and near the top of the monitor under the cursor.

/// Margin kept between the overlay and the edge of the display work area.
pub const OVERLAY_MARGIN: f64 = 24.0;
/// Distance from the top of the work area: close to the screen edge so the
/// overlay sits under the user's line of sight.
pub const TOP_MARGIN: f64 = 16.0;
/// Share of the work area width the overlay takes.
const OVERLAY_WIDTH_RATIO: f64 = 0.55;
/// The overlay never gets narrower than this, unless the display is smaller.
const OVERLAY_MIN_WIDTH: f64 = 560.0;
/// The overlay never gets wider than this, so text lines stay readable.
const OVERLAY_MAX_WIDTH: f64 = 960.0;
/// Width of the home start card, a single column of buttons and rows.
pub const OVERLAY_COMPACT_WIDTH: f64 = 460.0;
/// Share of the work area height the overlay may take.
const OVERLAY_HEIGHT_RATIO: f64 = 0.92;
/// The overlay never gets shorter than this, unless the display is smaller.
const OVERLAY_MIN_HEIGHT: f64 = 240.0;

/// An axis-aligned rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    /// Construct a rectangle.
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// A work area with no position and no size.
    pub fn empty() -> Self {
        Self::new(0.0, 0.0, 0.0, 0.0)
    }

    /// Ignore non-finite values and clamp the size to at least zero, matching
    /// the JavaScript `normalizeWorkArea` helper.
    pub fn normalized(self) -> Self {
        Self {
            x: finite(self.x, 0.0),
            y: finite(self.y, 0.0),
            width: finite(self.width, 0.0).max(0.0),
            height: finite(self.height, 0.0).max(0.0),
        }
    }
}

fn finite(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}

fn round(value: f64) -> f64 {
    value.round()
}

/// The overlay width for a display work area: the reading width for a meeting
/// or settings, or the narrow start-card column on the home route.
pub fn overlay_width(work_area: Rect, compact: bool) -> f64 {
    let area = work_area.normalized();
    if area.width <= 0.0 || area.height <= 0.0 {
        return 0.0;
    }
    let available_width = (area.width - 2.0 * OVERLAY_MARGIN).max(0.0);
    if compact {
        return OVERLAY_COMPACT_WIDTH.min(available_width);
    }
    round((area.width * OVERLAY_WIDTH_RATIO).clamp(0.0, OVERLAY_MAX_WIDTH))
        .max(OVERLAY_MIN_WIDTH)
        .min(available_width)
}

/// The overlay bounds for a display work area: horizontally centred, near the
/// top, never leaving the work area. `compact` keeps the window at the start
/// card's single-column width.
pub fn overlay_bounds(work_area: Rect, compact: bool) -> Rect {
    let area = work_area.normalized();
    if area.width <= 0.0 || area.height <= 0.0 {
        return Rect::empty();
    }

    let width = overlay_width(work_area, compact);

    let available_height = (area.height - TOP_MARGIN - OVERLAY_MARGIN).max(0.0);
    let height = round(area.height * OVERLAY_HEIGHT_RATIO)
        .max(OVERLAY_MIN_HEIGHT)
        .min(available_height);

    Rect::new(
        area.x + round((area.width - width) / 2.0),
        area.y + TOP_MARGIN,
        width,
        height,
    )
}

/// Round every field of a rectangle to whole pixels.
pub fn round_bounds(bounds: Rect) -> Rect {
    Rect::new(
        round(bounds.x),
        round(bounds.y),
        round(bounds.width),
        round(bounds.height),
    )
}

/// Top-centre placement used by the settings window.
pub fn settings_position(work_area: Rect, window_width: f64) -> (f64, f64) {
    let area = work_area.normalized();
    let x = area.x + ((area.width - window_width) / 2.0).round();
    let y = area.y + TOP_MARGIN;
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "expected {b}, got {a}");
    }

    #[test]
    fn overlay_is_centred_near_the_top() {
        let bounds = overlay_bounds(Rect::new(0.0, 0.0, 1600.0, 900.0), false);
        // 55% of the width (880), centred: x = 360.
        approx(bounds.x, 360.0);
        approx(bounds.y, TOP_MARGIN);
        approx(bounds.width, 880.0);
        approx(bounds.height, 828.0);
        // The centre of the overlay is the centre of the work area.
        approx(bounds.x + bounds.width / 2.0, 800.0);
    }

    #[test]
    fn overlay_respects_work_area_offset() {
        let bounds = overlay_bounds(Rect::new(-1920.0, 25.0, 1920.0, 1055.0), false);
        approx(bounds.x, -1920.0 + (1920.0 - bounds.width) / 2.0);
        approx(bounds.y, 25.0 + TOP_MARGIN);
        assert!(bounds.x >= -1920.0);
        assert!(bounds.x + bounds.width <= 0.0);
        assert!(bounds.y + bounds.height <= 25.0 + 1055.0);
    }

    #[test]
    fn wide_displays_are_capped() {
        let bounds = overlay_bounds(Rect::new(0.0, 0.0, 5120.0, 1440.0), false);
        approx(bounds.width, OVERLAY_MAX_WIDTH);
        approx(bounds.x, (5120.0 - OVERLAY_MAX_WIDTH) / 2.0);
    }

    #[test]
    fn the_home_start_card_is_compact_and_still_centred() {
        let area = Rect::new(0.0, 0.0, 1600.0, 900.0);
        let compact = overlay_bounds(area, true);
        approx(compact.width, OVERLAY_COMPACT_WIDTH);
        approx(compact.x, (1600.0 - OVERLAY_COMPACT_WIDTH) / 2.0);
        approx(compact.x + compact.width / 2.0, 800.0);
        approx(compact.height, 828.0);

        // The meeting and settings routes keep today's reading width.
        approx(overlay_width(area, true), OVERLAY_COMPACT_WIDTH);
        approx(overlay_width(area, false), 880.0);
    }

    #[test]
    fn a_compact_window_never_leaves_a_narrow_display() {
        // A display smaller than the card only gets what is left.
        let tiny = overlay_bounds(Rect::new(0.0, 0.0, 400.0, 700.0), true);
        assert_eq!(tiny.width, 352.0);
        assert_eq!(tiny.x, 24.0);
        assert_eq!(overlay_width(Rect::empty(), true), 0.0);
    }

    #[test]
    fn narrow_displays_keep_the_minimum_width_inside_the_work_area() {
        let bounds = overlay_bounds(Rect::new(0.0, 0.0, 1000.0, 700.0), false);
        approx(bounds.width, OVERLAY_MIN_WIDTH);
        approx(bounds.x, (1000.0 - 560.0) / 2.0);

        // A display smaller than the margins only gets what is left.
        let tiny = overlay_bounds(Rect::new(0.0, 0.0, 300.0, 200.0), false);
        assert_eq!(tiny.width, 252.0);
        assert_eq!(tiny.height, 160.0);
        assert_eq!(tiny.x, 24.0);
    }

    #[test]
    fn tiny_work_area_never_goes_negative() {
        let bounds = overlay_bounds(Rect::new(0.0, 0.0, 40.0, 30.0), false);
        assert!(bounds.width >= 0.0);
        assert!(bounds.height >= 0.0);
        assert!(bounds.width <= 40.0);
        assert!(bounds.height <= 30.0);
    }

    #[test]
    fn non_finite_area_is_normalized() {
        let bounds = overlay_bounds(Rect::new(f64::NAN, 0.0, f64::INFINITY, -10.0), false);
        assert!(bounds.width.is_finite());
        assert_eq!(bounds.width, 0.0);
        assert_eq!(bounds.height, 0.0);
    }

    #[test]
    fn round_bounds_rounds_every_field() {
        let rounded = round_bounds(Rect::new(1.4, 2.6, 10.5, 0.4));
        assert_eq!(rounded, Rect::new(1.0, 3.0, 11.0, 0.0));
    }

    #[test]
    fn settings_positions_top_center() {
        let (x, y) = settings_position(Rect::new(0.0, 0.0, 1600.0, 900.0), 400.0);
        assert_eq!((x, y), (600.0, 16.0));
    }
}
