//! How long the user has been idle. Reading this needs no permission.

/// Seconds since the last mouse movement or key press, system wide.
pub fn seconds_since_input() -> f64 {
    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
        let since = |kind| {
            CGEventSource::seconds_since_last_event_type(
                CGEventSourceStateID::CombinedSessionState,
                kind,
            )
        };
        since(CGEventType::MouseMoved).min(since(CGEventType::KeyDown))
    }
    #[cfg(not(target_os = "macos"))]
    {
        f64::MAX
    }
}
