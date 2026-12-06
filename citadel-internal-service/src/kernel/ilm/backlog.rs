//! How many messages the account's ILM still owes each peer. Read from the store ILM itself
//! reads its outbound queue from, so it is what ILM will retransmit, not a second count.

use super::channel::AgentChannel;
use super::HostIo;
use citadel_internal_service_connector::messenger::backend::CitadelWorkspaceBackend;
use citadel_internal_service_connector::messenger::PeerAddress;
use citadel_internal_service_types::{InternalServicePayload, InternalServiceRequest};
use intersession_layer_messaging::{Backend, MessageMetadata};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) async fn pending_by_peer(
    cid: u64,
    io: Arc<dyn HostIo>,
) -> Result<HashMap<u64, u32>, String> {
    let backend = CitadelWorkspaceBackend::with_channel(cid, AgentChannel::new(io));
    let pending = backend
        .get_pending_outbound()
        .await
        .map_err(|err| format!("{err:?}"))?;
    let mut by_peer: HashMap<u64, u32> = HashMap::new();
    for message in pending {
        let count = by_peer.entry(message.destination_id().cid).or_default();
        *count = count.saturating_add(1);
    }
    Ok(by_peer)
}

/// What the account's ILM still holds for `address`, each queued frame's contents decoded by
/// `id_of`: the frames redelivery must leave to ILM (kernel/conversations/redeliver.rs).
pub(crate) async fn held_for(
    cid: u64,
    io: Arc<dyn HostIo>,
    address: PeerAddress,
    id_of: impl Fn(&[u8]) -> Option<String>,
) -> Result<HashSet<String>, String> {
    let backend = CitadelWorkspaceBackend::with_channel(cid, AgentChannel::new(io));
    let pending = backend
        .get_pending_outbound()
        .await
        .map_err(|err| format!("{err:?}"))?;
    Ok(pending
        .iter()
        .filter(|message| message.destination_id() == address)
        .filter_map(|message| match message.contents() {
            InternalServicePayload::Request(InternalServiceRequest::Message {
                message, ..
            }) => id_of(message),
            _ => None,
        })
        .collect())
}
