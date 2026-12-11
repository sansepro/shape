//! Recovery admission for congestion-aware modes. The caller shares `reserved`
//! among all accounts in one direction; the configured channel is not a measured
//! estimate of the external link capacity.
use crate::config::{Policy, ShapeMode};

pub(super) fn channel_mode(p: &Policy) -> bool {
    matches!(p.mode, ShapeMode::Congestion | ShapeMode::Hybrid)
}

pub(super) fn available(p: &Policy, load: f64, channel: u64, reserved: f64) -> u64 {
    if !channel_mode(p) || !reserved.is_finite() { return 0; }
    let release_threshold = p.congestion * 0.9;
    (((release_threshold - load).max(0.) * channel as f64 - reserved).max(0.)).floor() as u64
}

// Give each remaining candidate a share of the unused budget. If the share is
// fractional in kbit, defer that increase rather than exceeding the budget.
pub(super) fn share(available: u64, candidates: usize) -> u64 {
    available / candidates.max(1) as u64
}
