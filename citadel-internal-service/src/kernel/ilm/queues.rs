//! How much each account's ILM may hold, and for how long -- stated here, at
//! the one place an agent ILM is started, because the crate has no defaults.

use super::HostIo;
use citadel_internal_service_connector::messenger::WrappedMessage;
use citadel_sdk::logging::warn;
use intersession_layer_messaging::{
    Expired, ExpiryReport, MessageMetadata, QueueLimits, QueueLimitsError, Queues,
};
use std::sync::Arc;
use std::time::Duration;

/// Per peer: the cap the crate hard-coded before it became configuration.
pub(crate) const MAX_PENDING_PER_PEER: usize = 1024;
/// Across all peers, per queue: eight wedged peers' worth.
pub(crate) const MAX_PENDING_TOTAL: usize = 8 * MAX_PENDING_PER_PEER;
/// A message neither side could move for a day is not coming.
pub(crate) const QUEUE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) fn agent_queues(
    cid: u64,
    io: Arc<dyn HostIo>,
) -> Result<Queues<WrappedMessage>, QueueLimitsError> {
    Ok(Queues {
        limits: QueueLimits::new(
            MAX_PENDING_PER_PEER,
            MAX_PENDING_TOTAL,
            QUEUE_TTL,
            QUEUE_TTL,
        )?,
        on_expired: Arc::new(ReportExpiry { cid, io }),
    })
}

/// Every expiry is logged with the message's identity and handed to the account
/// (`HostIo::frames_expired`). Logging alone used to be all: the conversation kept the message
/// at `sent` for good, and nothing ever sent it again.
struct ReportExpiry {
    cid: u64,
    io: Arc<dyn HostIo>,
}

impl ExpiryReport<WrappedMessage> for ReportExpiry {
    fn expired(&self, expired: Expired<WrappedMessage>) {
        let m = &expired.message;
        warn!(target: "citadel", "[ILM-EXPIRY] account {}: message {} to peer {} expired unacknowledged (queued at {} ms)", self.cid, m.message_id(), m.destination_id(), expired.queued_at_ms);
        self.io.frames_expired(self.cid, m.destination_id().cid);
    }
}
