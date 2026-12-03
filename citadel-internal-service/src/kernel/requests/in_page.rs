//! What the in-page agent refuses that the installed agent does, worded once.

use std::fmt::Display;

/// The SDK dials a WebSocket URL (`wss://org.example.net/`) only on native: its
/// `register_to_endpoint`/`recover_at_endpoint` are `cfg(not(target_family = "wasm"))`.
/// An in-page agent reaches a server by `ip:port` until that lands upstream.
pub(crate) fn no_endpoint_dial(endpoint: &impl Display) -> String {
    format!(
        "the in-page agent cannot dial {endpoint} yet: the SDK dials WebSocket URLs on native \
         only, so give the server as ip:port"
    )
}
