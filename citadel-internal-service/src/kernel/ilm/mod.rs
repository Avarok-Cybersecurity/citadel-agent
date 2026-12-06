//! One ILM per signed-in account, hosted by the agent.
//!
//! ILM must run in exactly one place per CID: the receiver's per-source delivery
//! frontier treats a second ILM's lower id sequence as duplicates, and each ILM
//! rewrites its whole tracker map. Hosting it here, rather than in a browser
//! window, is what lets every window of an account be an equal subscriber, and
//! lets the account receive with no window open at all
//! (citadel-workspace `docs/plans/multi-window-sessions.md`, mw3).
//!
//! The pieces are the connector's, over the agent's own I/O:
//! * storage: the connector's `CitadelWorkspaceBackend` over [`AgentChannel`],
//!   which answers its LocalDB requests in-process;
//! * wire: the connector's `wire` module, both ways, so every agent writes and
//!   reads the same frames;
//! * transport: the session's peer sinks ([`AgentTransport`]);
//! * delivery: [`AgentDelivery`], to the windows attached to the session.
//!
//! The agent's own effects are reached through [`HostIo`], so everything here is
//! tested against a double with no SDK and no sockets.

mod backlog;
mod channel;
mod delivery;
mod host;
mod io;
mod queues;
mod registry;
mod transport;

#[cfg(test)]
mod tests;

pub(crate) use backlog::{held_for, pending_by_peer};
pub(crate) use registry::IlmRegistry;

use citadel_internal_service_types::{
    InternalServiceRequest, InternalServiceResponse, MessageNotification,
};
use citadel_user::device_cert::DeviceId;
use futures::future::BoxFuture;

/// What an account's ILM needs from the agent around it.
pub(crate) trait HostIo: Send + Sync + 'static {
    /// Answer a LocalDB (or Batched) request for the account's own store.
    fn local_db(
        &self,
        request: InternalServiceRequest,
    ) -> BoxFuture<'static, InternalServiceResponse>;
    /// Put an encoded frame (`InternalServiceRequest::Message`) on the peer link.
    fn send_frame(&self, request: InternalServiceRequest)
        -> BoxFuture<'static, Result<(), String>>;
    /// The peers this account has a live P2P link to right now, each with the device of the
    /// peer's account that link reaches.
    fn connected_peers(&self, cid: u64) -> Vec<(u64, DeviceId)>;
    /// ILM's queue limit expired frames to `peer_cid` that the peer never acknowledged. What
    /// they carried may never have arrived, so the account looks for what to send again.
    fn frames_expired(&self, cid: u64, peer_cid: u64);
    /// Hand a delivered message on. `false` means nobody took it, and ILM keeps
    /// it to deliver again.
    fn deliver(&self, cid: u64, notification: MessageNotification) -> BoxFuture<'static, bool>;
}
