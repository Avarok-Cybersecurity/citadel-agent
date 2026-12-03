//! `citadel-multipath` over the agent's existing SDK channels.
//!
//! Adapters only: nothing here is wired into the session yet. A peer channel
//! becomes a `PeerPath` and the C2S channel a `ServerPath`'s link, so the
//! messenger can run over today's transports unchanged. Device identity is
//! the CID with slot 0, because the SDK keeps one session per CID until
//! device-keyed sessions land.

mod channel_link;
mod sdk;
mod server_path;

#[cfg(test)]
mod tests;

pub use channel_link::{ChannelError, ChannelLink, FrameSender, HealthProbe};
pub use sdk::{health_of, peer_path, PathStatusProbe, PeerChannelPath, SystemClock};
pub use server_path::{C2sError, C2sServerPath};
