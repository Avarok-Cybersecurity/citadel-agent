//! Receiving: frames from any path, the two-phase hand-off, and acks.

use super::ack::AckError;
use super::{Clock, Entropy, Messenger};
use crate::ids::{DeviceId, MessageId, PathId, Seq};
use crate::inbox::{Accepted, InboxRefusal, Received};
use crate::link::Frame;
use crate::outbox::OutboxStore;
use crate::path::{PeerPath, ServerPath};
use crate::state::{AccountState, CryptoError, DeviceCrypto, StateError};
use crate::wire::{AckBody, Kind, SealedEnvelope, WireError};
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

/// What one input produced.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Inbound {
    /// In order per sender. Hand them up, keep them, then call `commit`.
    pub received: Vec<Received>,
    /// Our envelopes the recipient device has now acknowledged.
    pub delivered: Vec<(DeviceId, MessageId)>,
    /// Our envelopes the server's mailbox dropped unread when their TTL
    /// passed: the sender's report for each turns into failed (part 3.3).
    pub expired: Vec<(DeviceId, MessageId)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecvError {
    Wire(WireError),
    /// Addressed to another device.
    Misaddressed(DeviceId),
    /// Arrived on a peer path but claims another sender.
    WrongPeer {
        path: DeviceId,
        claimed: DeviceId,
    },
    Crypto(CryptoError),
    Inbox(InboxRefusal),
    State(StateError),
    Store(String),
    Ack(AckError),
    /// The server path failed while taking from the mailbox.
    Server {
        down: bool,
    },
}

impl<S, P, A, C, K, O> Messenger<S, P, A, C, K, O>
where
    S: ServerPath,
    P: PeerPath,
    A: AccountState,
    C: DeviceCrypto,
    K: Clock + Entropy,
    O: OutboxStore,
{
    /// A frame arrived on `from`.
    pub async fn on_frame(&mut self, from: PathId, frame: Frame) -> Result<Inbound, RecvError> {
        let env = SealedEnvelope::from_frame(&frame).map_err(RecvError::Wire)?;
        if let PathId::Peer(path) = from {
            if env.header.from_device != path {
                return Err(RecvError::WrongPeer {
                    path,
                    claimed: env.header.from_device,
                });
            }
        }
        let mut inbound = Inbound::default();
        self.accept_envelope(&env, &mut inbound).await?;
        Ok(inbound)
    }

    /// Open, authenticate and absorb one envelope. Returns the (sender, seq)
    /// a mailbox item waits on before it may be acked, if any.
    pub(super) async fn accept_envelope(
        &mut self,
        env: &SealedEnvelope,
        inbound: &mut Inbound,
    ) -> Result<Option<(DeviceId, Seq)>, RecvError> {
        let h = &env.header;
        if h.to_device != self.me {
            return Err(RecvError::Misaddressed(h.to_device));
        }
        let plain = self.crypto.open(env).map_err(RecvError::Crypto)?;
        match h.kind {
            Kind::Ack => {
                let ack = AckBody::decode(&plain).map_err(RecvError::Wire)?;
                let retired = self.outbox.ack(h.from_device, ack.up_to);
                if !retired.is_empty() {
                    self.store
                        .remove_up_to(h.from_device, ack.up_to)
                        .await
                        .map_err(RecvError::Store)?;
                }
                inbound
                    .delivered
                    .extend(retired.iter().map(|e| (h.from_device, e.env.header.id)));
                Ok(None)
            }
            Kind::Data | Kind::Expired => {
                let body = (h.kind == Kind::Data).then_some(plain);
                self.accept_data(env, body, inbound).await
            }
        }
    }

    async fn accept_data(
        &mut self,
        env: &SealedEnvelope,
        body: Option<Vec<u8>>,
        inbound: &mut Inbound,
    ) -> Result<Option<(DeviceId, Seq)>, RecvError> {
        let h = &env.header;
        match self
            .inbox
            .accept(h.from_device, h.seq, h.id, body)
            .map_err(RecvError::Inbox)?
        {
            Accepted::Deliver(list) => {
                inbound.received.extend(list);
                // Tombstones alone wait on no one: commit them now.
                let before = self.inbox.committed(h.from_device);
                let after = self.inbox.commit(h.from_device, before);
                if after > before {
                    self.persist_and_ack(&[(h.from_device, after)]).await?;
                }
                Ok(Some((h.from_device, h.seq)))
            }
            Accepted::Held => Ok(Some((h.from_device, h.seq))),
            Accepted::Duplicate => {
                let committed = self.inbox.committed(h.from_device);
                if committed >= h.seq {
                    self.send_ack(h.from_device, committed)
                        .await
                        .map_err(RecvError::Ack)?;
                    Ok(None)
                } else {
                    Ok(Some((h.from_device, h.seq)))
                }
            }
        }
    }

    /// The caller has durably kept `received`. Advance the durable frontier,
    /// then ack each sender and the mailbox. Until this runs nothing is
    /// acknowledged, so a crash in between re-delivers rather than loses.
    pub async fn commit(&mut self, received: &[Received]) -> Result<(), RecvError> {
        let mut highest: BTreeMap<DeviceId, Seq> = BTreeMap::new();
        for r in received {
            let e = highest.entry(r.from).or_default();
            *e = (*e).max(r.seq);
        }
        let frontiers: Vec<(DeviceId, Seq)> = highest
            .into_iter()
            .map(|(from, seq)| (from, self.inbox.commit(from, seq)))
            .collect();
        self.persist_and_ack(&frontiers).await?;
        self.ack_mailbox().await
    }

    /// Make the frontiers durable, then tell each sender.
    async fn persist_and_ack(&mut self, frontiers: &[(DeviceId, Seq)]) -> Result<(), RecvError> {
        let me = self.me;
        self.update_account(|account| {
            for (from, seq) in frontiers {
                account.delivered.insert((me, *from), *seq);
            }
        })
        .await
        .map_err(RecvError::State)?;
        for (from, seq) in frontiers {
            self.send_ack(*from, *seq).await.map_err(RecvError::Ack)?;
        }
        Ok(())
    }
}
