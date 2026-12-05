//! Sending: fan out to every device of the recipient (M4).

use super::{Clock, Entropy, Messenger};
use crate::ids::{Cid, DeviceId, MessageId, Seq, Ttl};
use crate::outbox::{Expiry, OutboxEntry, OutboxRefusal, OutboxStore};
use crate::path::{Deposit, DeviceEntry, PeerPath, ServerPath};
use crate::state::{AccountState, CryptoError, DeviceCrypto, StateError};
use crate::wire::{Header, Kind};
use alloc::string::String;
use alloc::vec::Vec;

pub type Body<'a> = &'a [u8];

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SendOpts {
    /// Clamped by the server to its configured cap (M2). `None` retries until
    /// acknowledged.
    pub ttl: Option<Ttl>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Forward,
}

/// Where one device's copy stands when `send` returns. Delivery itself is
/// confirmed later, by the device's ack, as `Event::Delivered`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent(Route),
    Stored(Deposit),
    /// No path can carry it now; it goes out when one comes up.
    Held,
    /// A path refused it; the outbox tries again on schedule.
    Retrying {
        down: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub id: MessageId,
    pub per_device: Vec<(DeviceId, Outcome)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// The recipient's devices are unknown and the server is unreachable.
    NoDirectory(Cid),
    /// The recipient has no devices to send to.
    NoDevices(Cid),
    /// A group send named no member.
    NoRecipients,
    /// More recipient devices than one send may seal for (`Limits::max_recipients`). Refused
    /// before any seq is minted.
    TooManyRecipients {
        devices: usize,
        cap: usize,
    },
    Outbox(OutboxRefusal),
    Crypto(CryptoError),
    State(StateError),
    /// Minted and queued in memory, so it still goes out, but not durably
    /// stored: a restart before its ack would lose it.
    NotDurable {
        report: Report,
        why: String,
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
    /// Queue `body` for every device of `to` and make one attempt at each.
    pub async fn send(
        &mut self,
        to: Cid,
        body: Body<'_>,
        opts: SendOpts,
    ) -> Result<Report, SendError> {
        self.send_group(&[to], body, opts).await
    }

    /// The group mailbox (v1): one sealed copy for every device of every member of `to`, under
    /// one message id, each in its own device's seq stream. All or nothing at the door: a
    /// member whose devices are unknown or who has none, or more devices than `Limits::max_recipients`, refuses
    /// the whole send before any seq is minted.
    pub async fn send_group(
        &mut self,
        to: &[Cid],
        body: Body<'_>,
        opts: SendOpts,
    ) -> Result<Report, SendError> {
        let me = self.me;
        let mut targets: Vec<DeviceEntry> = Vec::new();
        for cid in to {
            let Some(set) = self.directory(*cid).await else {
                return Err(SendError::NoDirectory(*cid));
            };
            if !set.0.iter().any(|e| e.device != me) {
                return Err(SendError::NoDevices(*cid));
            }
            for entry in set.0.iter().filter(|e| e.device != me) {
                if !targets.iter().any(|t| t.device == entry.device) {
                    targets.push(entry.clone());
                }
            }
        }
        if targets.is_empty() {
            return Err(SendError::NoRecipients);
        }
        if targets.len() > self.limits.max_recipients {
            return Err(SendError::TooManyRecipients {
                devices: targets.len(),
                cap: self.limits.max_recipients,
            });
        }
        let weight = body.len() as u64;
        self.outbox
            .room_for(targets.len(), weight.saturating_mul(targets.len() as u64))
            .map_err(SendError::Outbox)?;
        let seqs = self.mint_seqs(&targets).await?;
        let id = self.env.message_id();
        let now = self.env.now();
        let mut entries = Vec::with_capacity(targets.len());
        for (target, seq) in targets.iter().zip(seqs) {
            let header = Header {
                id,
                from_device: me,
                to_device: target.device,
                seq,
                kind: Kind::Data,
                ttl: opts.ttl,
            };
            let expiry = match opts.ttl {
                None => None,
                Some(ttl) => {
                    let tomb = Header {
                        id: self.env.message_id(),
                        kind: Kind::Expired,
                        ttl: None,
                        ..header.clone()
                    };
                    let tombstone = self
                        .crypto
                        .seal_for(&target.key, tomb, &[])
                        .map_err(SendError::Crypto)?;
                    Some(Expiry {
                        at: now.plus(ttl.0),
                        tombstone,
                    })
                }
            };
            let env = self
                .crypto
                .seal_for(&target.key, header, body)
                .map_err(SendError::Crypto)?;
            entries.push(OutboxEntry {
                env,
                expiry,
                next_try: now,
                attempts: 0,
                weight,
            });
        }
        let mut not_durable = None;
        for entry in &entries {
            self.outbox
                .insert(entry.clone())
                .map_err(SendError::Outbox)?;
            if let Err(why) = self.store.put(entry).await {
                not_durable.get_or_insert(why);
            }
        }
        let mut per_device = Vec::with_capacity(entries.len());
        for entry in entries {
            let key = entry.key();
            if let Some(outcome) = self.dispatch(key).await {
                per_device.push((key.0, outcome));
            }
        }
        let report = Report { id, per_device };
        match not_durable {
            None => Ok(report),
            Some(why) => Err(SendError::NotDurable { report, why }),
        }
    }

    /// Assign the next seq toward each target and make it durable BEFORE any
    /// envelope exists, so a crash can never mint the same seq twice.
    async fn mint_seqs(&mut self, targets: &[DeviceEntry]) -> Result<Vec<Seq>, SendError> {
        let me = self.me;
        let floors: Vec<Seq> = targets
            .iter()
            .map(|t| self.outbox.acked(t.device))
            .collect();
        let seqs = self
            .update_account(|account| {
                targets
                    .iter()
                    .zip(&floors)
                    .map(|(t, floor)| {
                        let stored = account
                            .send_seq
                            .get(&(me, t.device))
                            .copied()
                            .unwrap_or_default();
                        // Defensive: never mint at or below what the device has
                        // already acknowledged, whatever the account says.
                        let next = stored.max(*floor).next();
                        account.send_seq.insert((me, t.device), next);
                        next
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(SendError::State)?;
        Ok(seqs)
    }
}
