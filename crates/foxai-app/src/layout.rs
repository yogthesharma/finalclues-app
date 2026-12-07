//! Pure placement and sizing maths for the FinalClues overlay windows.
//!
//! Ported from the legacy Electron `managers/panel-layout.js` and the
//! positioning code in `managers/window.manager.js`. Nothing here touches a
//! windowing system, so the arithmetic is unit tested directly.
//!
//! The two-panel overlay of the Electron app (left context panel and right say
//! panel) collapses into the single `overlay` window in fox-app, but the layout
//! maths is kept identical so the overlay docks exactly where the context panel
//! used to.

/// Margin kept between a panel and the edge of the display work area.
pub const PANEL_MARGIN: f64 = 24.0;
/// Gap between the context and say panels.
pub const PANEL_GAP: f64 = 12.0;
const CONTEXT_WIDTH_RATIO: f64 = 0.46;
const SAY_WIDTH_RATIO: f64 = 0.34;
const SAY_HEIGHT_RATIO: f64 = 0.6;
/// Distance from the top of the work area used by settings and the command bar.
pub const TOP_MARGIN: f64 = 20.0;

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

/// The two panels of the overlay, relative to the active display's work area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelLayout {
    /// Left context panel: the `overlay` window and the `diagram` window.
    pub context: Rect,
    /// Right say panel: kept for parity with the Electron layout.
    pub say: Rect,
}

/// Compute the context and say panel bounds for a display work area.
pub fn compute_panel_layout(work_area: Rect) -> PanelLayout {
    let area = work_area.normalized();

    let context = Rect::new(
        area.x + PANEL_MARGIN,
        area.y + PANEL_MARGIN,
        round(area.width * CONTEXT_WIDTH_RATIO)
            .min((area.width - 2.0 * PANEL_MARGIN).round().max(0.0)),
        (area.height - 2.0 * PANEL_MARGIN).round().max(0.0),
    );

    let say_x = context.x + context.width + PANEL_GAP;
    let say = Rect::new(
        say_x,
        context.y,
        (area.width * SAY_WIDTH_RATIO)
            .round()
            .min(
                (area.x + area.width - PANEL_MARGIN - say_x)
                    .round()
                    .max(0.0),
            )
            .max(0.0),
        (area.height * SAY_HEIGHT_RATIO).round().max(0.0),
    );

    PanelLayout { context, say }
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

/// Content metrics the renderer reports for fit-to-content sizing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ContentMetrics {
    /// Number of lines in the answer.
    pub line_count: Option<f64>,
    /// Average line length in characters.
    pub avg_line_length: Option<f64>,
}

/// Compute a content-fitted window size from the legacy `computeContentWindowSize`.
pub fn compute_content_window_size(
    content_metrics: Option<ContentMetrics>,
    work_area: Rect,
) -> (f64, f64) {
    let area = work_area.normalized();
    let mut width = 840.0;
    let mut height = 480.0;

    if let Some(metrics) = content_metrics {
        let line_count = finite(metrics.line_count.unwrap_or(20.0), 20.0);
        let avg_line_length = finite(metrics.avg_line_length.unwrap_or(80.0), 80.0);
        width = (avg_line_length * 8.0).max(500.0).min(area.width * 0.8);
        height = (line_count * 25.0 + 100.0)
            .max(300.0)
            .min(area.height * 0.8);
    }

    (round(width), round(height))
}

/// Top-centre placement used by the settings window.
pub fn settings_position(work_area: Rect, window_width: f64) -> (f64, f64) {
    let area = work_area.normalized();
    let x = area.x + ((area.width - window_width) / 2.0).round();
    let y = area.y + TOP_MARGIN;
    (x, y)
}

/// Top-left placement used by the legacy command bar.
pub fn main_position(work_area: Rect) -> (f64, f64) {
    let area = work_area.normalized();
    (area.x + 50.0, area.y + TOP_MARGIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "expected {b}, got {a}");
    }

    #[test]
    fn layout_matches_legacy_ratios() {
        let layout = compute_panel_layout(Rect::new(0.0, 0.0, 1600.0, 900.0));
        approx(layout.context.x, 24.0);
        approx(layout.context.y, 24.0);
        approx(layout.context.width, 736.0);
        approx(layout.context.height, 852.0);
        approx(layout.say.x, 772.0);
        approx(layout.say.width, 544.0);
        approx(layout.say.height, 540.0);
    }

    #[test]
    fn layout_respects_work_area_offset() {
        let layout = compute_panel_layout(Rect::new(-1920.0, 0.0, 1920.0, 1080.0));
        approx(layout.context.x, -1896.0);
        approx(layout.context.width, 883.0);
        // Say panel is clamped inside the work area's right edge.
        approx(
            layout.say.x,
            layout.context.x + layout.context.width + PANEL_GAP,
        );
        assert!(layout.say.x + layout.say.width <= -1920.0 + 1920.0 - PANEL_MARGIN + 1.0);
    }

    #[test]
    fn tiny_work_area_never_goes_negative() {
        let layout = compute_panel_layout(Rect::new(0.0, 0.0, 40.0, 30.0));
        assert!(layout.context.width >= 0.0);
        assert!(layout.context.height >= 0.0);
        assert!(layout.say.width >= 0.0);
    }

    #[test]
    fn non_finite_area_is_normalized() {
        let layout = compute_panel_layout(Rect::new(f64::NAN, 0.0, f64::INFINITY, -10.0));
        assert!(layout.context.width.is_finite());
        assert_eq!(layout.context.height, 0.0);
    }

    #[test]
    fn round_bounds_rounds_every_field() {
        let rounded = round_bounds(Rect::new(1.4, 2.6, 10.5, 0.4));
        assert_eq!(rounded, Rect::new(1.0, 3.0, 11.0, 0.0));
    }

    #[test]
    fn content_window_defaults_and_metrics() {
        let area = Rect::new(0.0, 0.0, 1600.0, 900.0);
        assert_eq!(compute_content_window_size(None, area), (840.0, 480.0));

        let metrics = ContentMetrics {
            line_count: Some(20.0),
            avg_line_length: Some(80.0),
        };
        // width = min(max(640, 500), 1280) = 640; height = min(max(600, 300), 720) = 600
        assert_eq!(
            compute_content_window_size(Some(metrics), area),
            (640.0, 600.0)
        );
    }

    #[test]
    fn settings_positions_top_center() {
        let (x, y) = settings_position(Rect::new(0.0, 0.0, 1600.0, 900.0), 400.0);
        assert_eq!((x, y), (600.0, 20.0));
    }
}
