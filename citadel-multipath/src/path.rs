//! Paths: what the messenger can reach through a link (part 2.3).

use crate::ids::{Cid, Cursor, DeviceId, Instant, Pointer, Ttl};
use crate::link::{FrameLink, LinkError};
use crate::plan::Presence;
use crate::server::Expired;
use crate::wire::{decode_versioned, encode_versioned, SealedEnvelope, WireError};
use alloc::vec::Vec;
use minicbor::{Decode, Encode};

/// Direct to one device of the recipient.
pub trait PeerPath: FrameLink {
    fn device(&self) -> DeviceId;
}

/// A device's long-term public key, as published in the device directory.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
#[cbor(transparent)]
pub struct DeviceKey(#[cbor(n(0), with = "minicbor::bytes")] pub Vec<u8>);

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct DeviceEntry {
    #[n(0)]
    pub device: DeviceId,
    #[n(1)]
    pub key: DeviceKey,
    #[n(2)]
    pub presence: Presence,
}

/// Every device of one account, with keys and presence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Encode, Decode)]
#[cbor(transparent)]
pub struct DeviceSet(#[n(0)] pub Vec<DeviceEntry>);

/// A durable deposit, and the expiry the server actually applied.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Deposit {
    #[n(0)]
    pub pointer: Pointer,
    #[n(1)]
    pub expires_at: Instant,
}

/// What the server did with a relay: forwarded it live, or decided the device
/// is offline and deposited it (M5).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum RelayOutcome {
    #[n(0)]
    Forwarded,
    #[n(1)]
    Stored(#[n(0)] Deposit),
}

/// One item a device's mailbox holds: an envelope sealed to it, or the
/// server's receipt that one of this device's own deposits expired unread
/// (part 3.3). Receipts are taken and acked like envelopes, so a crash
/// between take and ack delivers them again.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub enum Held {
    #[n(0)]
    Envelope(#[n(0)] SealedEnvelope),
    #[n(1)]
    Expired(#[n(0)] Expired),
}

impl Held {
    /// Versioned CBOR, for a store that keeps items as bytes.
    pub fn encode(&self) -> Vec<u8> {
        encode_versioned(self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        decode_versioned(bytes)
    }

    /// What the item counts against the mailbox's byte totals: its encoding.
    pub fn bytes(&self) -> u64 {
        match self {
            Held::Envelope(env) => env.to_frame().0.len() as u64,
            Held::Expired(receipt) => encode_versioned(receipt).len() as u64,
        }
    }
}

/// Items taken from this device's mailbox, in cursor order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Encode, Decode)]
#[cbor(transparent)]
pub struct Batch(#[n(0)] pub Vec<(Cursor, Held)>);

/// To the central server: relay, presence, device directory, mailbox.
///
/// Frames the server relays TO this device arrive through `recv`.
pub trait ServerPath: FrameLink {
    async fn relay(
        &mut self,
        to: DeviceId,
        env: SealedEnvelope,
    ) -> Result<RelayOutcome, Self::Error>;
    async fn devices(&mut self, cid: Cid) -> Result<DeviceSet, Self::Error>;
    /// Idempotent on the envelope's `MessageId`.
    async fn deposit(
        &mut self,
        to: DeviceId,
        env: SealedEnvelope,
        ttl: Option<Ttl>,
    ) -> Result<Deposit, Self::Error>;
    /// Never deletes: an item stays until `ack` covers it.
    async fn take(&mut self, after: Cursor, max: u32) -> Result<Batch, Self::Error>;
    async fn ack(&mut self, up_to: Cursor) -> Result<(), Self::Error>;
}

/// Where the notification subsystem reaches a device (Web Push, APNs, FCM).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushTarget(pub Vec<u8>);

/// An instruction plus preview, sealed to the recipient device (part 3.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedNotice(pub Vec<u8>);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NotifyOutcome {
    Accepted,
    /// The target is gone for good; the server unregisters it.
    TargetGone,
}

/// The notification subsystem, as the SERVER sees it. Clients never push.
pub trait NotifyPath {
    type Error: LinkError;
    async fn notify(
        &mut self,
        to: &PushTarget,
        notice: SealedNotice,
    ) -> Result<NotifyOutcome, Self::Error>;
}

/// A node with no notification subsystem says so explicitly. Never a default.
#[derive(Copy, Clone, Debug)]
pub struct NoNotify;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NoNotifyError;

impl LinkError for NoNotifyError {
    fn is_down(&self) -> bool {
        true
    }
}

impl NotifyPath for NoNotify {
    type Error = NoNotifyError;

    async fn notify(
        &mut self,
        _: &PushTarget,
        _: SealedNotice,
    ) -> Result<NotifyOutcome, NoNotifyError> {
        Err(NoNotifyError)
    }
}
