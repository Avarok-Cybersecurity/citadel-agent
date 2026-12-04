//! The vocabulary of the pure core: what goes in, what comes out. Plain data, no I/O.

use crate::kernel::retry_notice::{notice, Retry};
use citadel_internal_service_types::{
    P2pPathReport, RetryReason, RetryTarget, SupervisorNotification, SupervisorState,
};
use std::time::Duration;

pub type Cid = u64;

/// A point on the supervisor's clock, in milliseconds. The core never reads a clock: every
/// input carries the time it happened, so a test advances time by constructing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Millis(pub u64);

impl Millis {
    pub fn after(self, wait: Duration) -> Millis {
        let wait = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        Millis(self.0.saturating_add(wait))
    }

    pub fn since(self, earlier: Millis) -> Duration {
        Duration::from_millis(self.0.saturating_sub(earlier.0))
    }
}

/// Where the account's server link stands, as `kernel/reconnect` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    Up,
    Reconnecting,
    /// The session is over; the core goes quiet for good.
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    Ok {
        rtt: Duration,
    },
    /// The server did not answer in time: evidence the path is dead.
    Timeout,
    /// The probe could not be made; says nothing about the path.
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialOutcome {
    Connected,
    Failed,
    /// Refused because an exchange with the peer is already under way (most often the peer's
    /// own dial, crossing ours). That exchange's `PeerUp` is the answer; it is not a failure.
    InProgress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Tick {
        now: Millis,
    },
    /// The set of interfaces or addresses changed.
    NetworkChanged {
        now: Millis,
    },
    ServerProbe {
        now: Millis,
        outcome: ProbeOutcome,
    },
    ServerLink {
        now: Millis,
        state: LinkStatus,
    },
    /// `ForceReconnect` could not end the link; it is as it was.
    ForceFailed {
        now: Millis,
    },
    PeerLost {
        now: Millis,
        peer: Cid,
    },
    /// The user ended the connection on purpose: it is not to be redialled, and a window
    /// that had it open no longer asks for it.
    PeerReleased {
        now: Millis,
        peer: Cid,
    },
    PeerUp {
        now: Millis,
        peer: Cid,
        path: P2pPathReport,
    },
    /// Word that `peer` is there to be reached (it asked to connect or to register): a
    /// dial that was backing off is due now.
    PeerReachable {
        now: Millis,
        peer: Cid,
    },
    PeerPath {
        now: Millis,
        peer: Cid,
        path: P2pPathReport,
    },
    DialResult {
        now: Millis,
        peer: Cid,
        outcome: DialOutcome,
    },
    /// Messages still queued for `peer` in the account's ILM.
    Backlog {
        peer: Cid,
        pending: u32,
    },
    /// A window has `peer` open (a chat or a call) until `until`.
    Interest {
        peer: Cid,
        until: Millis,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// A fast liveness check of the server link.
    ProbeServer,
    /// Hand the link to `kernel/reconnect` now, instead of waiting out the keep-alive.
    ForceReconnect,
    /// QUIC endpoints rebind to the new local address.
    RebindTransports,
    DialPeer {
        peer: Cid,
    },
    /// Re-arm the SDK's path campaign for `peer`.
    UpgradePath {
        peer: Cid,
        restore_udp: bool,
    },
    Report(SupervisorEvent),
}

/// Why the supervisor started healing the server link. For logs; windows are told only that
/// it is healing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealCause {
    /// The link dropped and `kernel/reconnect` is bringing it back.
    LinkLost,
    /// The server stopped answering probes.
    ProbesMissed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupervisorEvent {
    Healing {
        cause: HealCause,
    },
    Healed,
    PeerDialing {
        peer_cid: Cid,
    },
    PeerRestored {
        peer_cid: Cid,
        path: P2pPathReport,
    },
    Degraded {
        peer_cid: Cid,
    },
    /// A peer still on the relay had its direct-route campaign re-armed: the `attempt`th since it
    /// went on the relay, the next one due in `next_in`.
    PathRetry {
        peer_cid: Cid,
        attempt: u32,
        next_in: Duration,
    },
    /// The network watch ended or would not open; the `attempt`th reopen is due in `next_in`.
    WatchRetry {
        attempt: u32,
        next_in: Duration,
    },
    /// The network watch is open again, on its `attempt`th reopen.
    WatchRestored {
        attempt: u32,
    },
}

impl SupervisorEvent {
    /// What the windows of session `cid` are told.
    pub fn wire(self, cid: Cid) -> SupervisorNotification {
        let (peer_cid, state, retry) = match self {
            Self::Healing { .. } => (None, SupervisorState::Healing, None),
            Self::Healed => (None, SupervisorState::Healed, None),
            Self::PeerDialing { peer_cid } => (Some(peer_cid), SupervisorState::Healing, None),
            Self::PeerRestored { peer_cid, .. } => (Some(peer_cid), SupervisorState::Healed, None),
            Self::Degraded { peer_cid } => (Some(peer_cid), SupervisorState::Degraded, None),
            Self::PathRetry {
                peer_cid,
                attempt,
                next_in,
            } => (
                Some(peer_cid),
                SupervisorState::Degraded,
                Some(retry(
                    RetryTarget::DirectRoute,
                    attempt,
                    RetryReason::Relayed,
                    next_in,
                )),
            ),
            Self::WatchRetry { attempt, next_in } => (
                None,
                SupervisorState::Degraded,
                Some(retry(
                    RetryTarget::NetworkWatch,
                    attempt,
                    RetryReason::WatchStopped,
                    next_in,
                )),
            ),
            Self::WatchRestored { attempt } => (
                None,
                SupervisorState::Healed,
                Some(Retry {
                    target: RetryTarget::NetworkWatch,
                    attempt,
                    reason: None,
                    next: None,
                }),
            ),
        };
        notice(cid, peer_cid, state, retry)
    }
}

fn retry(target: RetryTarget, attempt: u32, reason: RetryReason, next_in: Duration) -> Retry {
    Retry {
        target,
        attempt,
        reason: Some(reason),
        next: Some(next_in),
    }
}
