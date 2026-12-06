//! ILM's frames to and from the account's peer links.

use super::HostIo;
use async_trait::async_trait;
use citadel_internal_service_connector::messenger::{wire, PeerAddress, WrappedMessage};
use intersession_layer_messaging::{
    InboundFrame, MessageMetadata, NetworkError, OutboundFrame, UnderlyingSessionTransport,
};
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::Mutex;

pub(crate) struct AgentTransport {
    cid: u64,
    io: Arc<dyn HostIo>,
    inbound: Mutex<UnboundedReceiver<InboundFrame<WrappedMessage>>>,
}

impl AgentTransport {
    /// The transport, and the sender the peer read streams feed it through.
    pub(crate) fn new(
        cid: u64,
        io: Arc<dyn HostIo>,
    ) -> (Self, UnboundedSender<InboundFrame<WrappedMessage>>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (
            Self {
                cid,
                io,
                inbound: Mutex::new(rx),
            },
            tx,
        )
    }
}

#[async_trait]
impl UnderlyingSessionTransport for AgentTransport {
    type Message = WrappedMessage;

    async fn next_message(&self) -> Option<InboundFrame<Self::Message>> {
        self.inbound.lock().await.recv().await
    }

    /// Encoded exactly as a browser encodes it (the shared `wire` module), then
    /// put on the peer's link as a `Message` would be. Only while that link reaches the
    /// device the frame is for: a conversation is one device's, and its frames wait for it.
    async fn send_message(
        &self,
        frame: OutboundFrame<Self::Message>,
    ) -> Result<(), NetworkError<OutboundFrame<Self::Message>>> {
        let to = frame.payload.destination_id();
        if !self.connected_peers().await.contains(&to) {
            return Err(NetworkError::ConnectionError(format!(
                "no live link reaches {to}; its frames wait for one"
            )));
        }
        let request = wire::to_request(frame).map_err(|err| {
            NetworkError::ConnectionError(format!("refusing an outgoing ILM frame: {err}"))
        })?;
        self.io
            .send_frame(request)
            .await
            .map_err(NetworkError::ConnectionError)
    }

    async fn connected_peers(&self) -> Vec<<Self::Message as MessageMetadata>::PeerId> {
        self.io
            .connected_peers(self.cid)
            .into_iter()
            .map(|(cid, device)| PeerAddress::new(cid, device))
            .collect()
    }

    /// This account's own device never crosses the wire: a peer names it from the link a
    /// frame arrives over. Here it is only what an arrived frame is addressed to
    /// (`IlmHost::arrived_over`) and what a send to the account itself is refused as.
    fn local_id(&self) -> <Self::Message as MessageMetadata>::PeerId {
        PeerAddress::first_device(self.cid)
    }
}
