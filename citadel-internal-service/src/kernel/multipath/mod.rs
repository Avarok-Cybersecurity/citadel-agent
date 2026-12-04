//! `citadel-multipath` over the agent's existing SDK channels.
//!
//! Adapters, not yet wired into the session: a peer channel becomes a
//! `PeerPath`, and the C2S channel a `ServerPath` that speaks the workspace
//! server's forwarding, directory and mailbox operations (`C2sServerPath`). Device
//! identity is the CID with slot 0, because the SDK keeps one session per CID
//! until device-keyed sessions land.

mod channel_link;
mod sdk;
mod server_path;

#[cfg(test)]
mod server_path_messenger_tests;
#[cfg(test)]
mod server_path_tests;
#[cfg(test)]
mod tests;

pub use channel_link::{ChannelError, ChannelLink, FrameSender, HealthProbe};
pub use sdk::{health_of, peer_path, PathStatusProbe, PeerChannelPath, SystemClock};
pub use server_path::{C2sError, C2sServerPath};
