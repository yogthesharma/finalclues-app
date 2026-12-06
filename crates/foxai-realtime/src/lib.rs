//! fox-realtime WebSocket client (contract C3).
//!
//! [`RealtimeClient::connect`] spawns a task that owns one WebSocket to
//! fox-realtime: it performs the `hello` handshake, reconnects with the C3
//! backoff schedule, keeps the access token fresh, re-sends the sticky session
//! setup after a non-resumed session, and streams audio as the 1029-byte C3
//! binary frames.
//!
//! Note on permessage-deflate: the `tungstenite` crate removed its `deflate`
//! feature (the implementation had a known vulnerability), so the connection is
//! opened without permessage-deflate even though C3 enables it. This is the
//! documented fallback in the job description.

mod client;

pub use client::{
    BackoffSchedule, FatalReason, IDLE_TIMEOUT, RealtimeClient, RealtimeConfig, RealtimeEvent,
    RealtimeHandle, SIGNED_OUT_CLOSE_REASON,
};
