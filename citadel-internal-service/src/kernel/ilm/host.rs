//! One account's ILM: started over the agent's I/O, fed the frames its peers' links carry, and
//! addressing each conversation to the peer's device its link reaches.

use super::channel::AgentChannel;
use super::delivery::AgentDelivery;
use super::registry::AGENT_ILM_OPTIONS;
use super::transport::AgentTransport;
use super::HostIo;
use citadel_internal_service_connector::messenger::backend::CitadelWorkspaceBackend;
use citadel_internal_service_connector::messenger::wire::ArrivedOver;
use citadel_internal_service_connector::messenger::{CompressionHint, PeerAddress, WrappedMessage};
use citadel_internal_service_types::{
    InternalServicePayload, InternalServiceRequest, SecurityLevel,
};
use citadel_user::device_cert::{DeviceId, FIRST_DEVICE};
use intersession_layer_messaging::{BackendError, InboundFrame, PeerCapabilities, Queues, ILM};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

pub(crate) type AgentIlm =
    ILM<WrappedMessage, CitadelWorkspaceBackend<AgentChannel>, AgentDelivery, AgentTransport>;

/// One account's ILM and the way frames are fed to it.
pub(crate) struct IlmHost {
    pub(super) cid: u64,
    ilm: AgentIlm,
    pub(super) inbound: UnboundedSender<InboundFrame<WrappedMessage>>,
    io: Arc<dyn HostIo>,
    /// The device each peer's link last reached: where a message to a peer with no live link
    /// waits (`address_of`).
    last_device: Mutex<HashMap<u64, DeviceId>>,
}

impl IlmHost {
    /// The error is reduced to its text: ILM's own error type carries a whole
    /// message inline, and nothing here acts on more than what it says.
    pub(super) async fn start(cid: u64, io: Arc<dyn HostIo>) -> Result<Self, String> {
        let rosters = super::roster_io::Rosters::start(cid, io.clone()).await?;
        let queues = super::queues::agent_queues(cid, io.clone(), rosters)
            .map_err(|err| format!("{err:?}"))?;
        Self::start_with(cid, io, queues).await
    }

    pub(super) async fn start_with(
        cid: u64,
        io: Arc<dyn HostIo>,
        queues: Queues<WrappedMessage>,
    ) -> Result<Self, String> {
        let backend = CitadelWorkspaceBackend::with_channel(cid, AgentChannel::new(io.clone()));
        let (transport, inbound) = AgentTransport::new(cid, io.clone());
        let delivery = AgentDelivery {
            cid,
            io: io.clone(),
        };
        let ilm = ILM::new(backend, delivery, transport, AGENT_ILM_OPTIONS, queues)
            .await
            .map_err(|err: BackendError<WrappedMessage>| format!("{err:?}"))?;
        Ok(Self {
            cid,
            ilm,
            inbound,
            io,
            last_device: Mutex::default(),
        })
    }

    /// The device of `peer_cid` this account's live link reaches, if one is up.
    fn link_device(&self, peer_cid: u64) -> Option<DeviceId> {
        let device = self
            .io
            .connected_peers(self.cid)
            .into_iter()
            .find_map(|(cid, device)| (cid == peer_cid).then_some(device))?;
        let _ = self.last_device.lock().insert(peer_cid, device);
        Some(device)
    }

    /// The conversation a message for `peer_cid` joins: the device its link reaches; with no
    /// link, the device it last reached; for a peer not reached since this host started, the
    /// account's first device, the one every account has.
    fn address_of(&self, peer_cid: u64) -> PeerAddress {
        let device = self.link_device(peer_cid).or_else(|| {
            let remembered = self.last_device.lock().get(&peer_cid).copied();
            remembered
        });
        PeerAddress::new(peer_cid, device.unwrap_or(FIRST_DEVICE))
    }

    /// Where a frame from `peer_cid` arrived: over its live link, whose device names the
    /// conversation. `None` when no link is up: the frame came over none this agent holds.
    pub(super) fn arrived_over(&self, peer_cid: u64) -> Option<ArrivedOver> {
        Some(ArrivedOver {
            sender_device: self.link_device(peer_cid)?,
            local: PeerAddress::first_device(self.cid),
        })
    }

    /// What `peer_cid`'s ILM last advertised, as far as this one also offers it.
    pub(crate) fn peer_capabilities(&self, peer_cid: u64) -> PeerCapabilities {
        self.ilm.peer_capabilities(self.address_of(peer_cid))
    }

    /// Queue `message` for every device of `peer_cid`'s account. `Ok` means ILM has it and will
    /// keep sending it until the account's devices acknowledge -- not that it arrived.
    pub(crate) async fn send(
        &self,
        peer_cid: u64,
        request_id: Uuid,
        message: Vec<u8>,
        security_level: SecurityLevel,
        hint: Option<CompressionHint>,
    ) -> Result<(), String> {
        // The account's own devices get their copies of what it sends to others (the fan-out's
        // own targets); a message addressed to the account itself has no peer to reach.
        if peer_cid == self.cid {
            return Err("Cannot send message to self".to_string());
        }
        let payload = InternalServicePayload::Request(InternalServiceRequest::Message {
            request_id,
            message,
            cid: self.cid,
            peer_cid: Some(peer_cid),
            security_level,
        });
        self.ilm
            .send_to_account(peer_cid, payload, hint)
            .await
            .map_err(|err| super::refusal::refusal(&err))
    }
}
