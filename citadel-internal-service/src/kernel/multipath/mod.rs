//! `citadel-multipath` over the agent's existing SDK channels.
//!
//! A peer channel becomes a `PeerPath`, and the C2S channel a `ServerPath` that speaks the
//! workspace server's forwarding, directory and mailbox operations (`C2sServerPath`). The C2S
//! reader hands a session's server-operation frames to its attached path (`c2s_demux`). Device
//! identity is the CID with slot 0, because the SDK keeps one session per CID
//! until device-keyed sessions land.

mod c2s_demux;
mod channel_link;
mod rate_limited;
mod sdk;
mod server_path;

#[cfg(test)]
mod c2s_demux_tests;
#[cfg(test)]
mod rate_limited_tests;
#[cfg(test)]
mod server_path_messenger_tests;
#[cfg(test)]
mod server_path_tests;
#[cfg(test)]
mod tests;

pub(crate) use c2s_demux::{ServerFrameRoutes, SessionLinkStatus, SERVER_FRAMES_HELD};
pub use channel_link::{ChannelError, ChannelLink, FrameSender, HealthProbe};
pub use rate_limited::{IoSleeper, RateLimitBackoff, Sleeper};
pub use sdk::{health_of, peer_path, PathStatusProbe, PeerChannelPath, SystemClock};
pub use server_path::{C2sError, C2sServerPath};
