//! Paths: what the messenger can reach through a link (part 2.3).

use crate::ids::{Cid, Cursor, DeviceId, Instant, Pointer, Ttl};
use crate::link::{FrameLink, LinkError};
use crate::plan::Presence;
use crate::wire::SealedEnvelope;
use alloc::vec::Vec;

/// Direct to one device of the recipient.
pub trait PeerPath: FrameLink {
    fn device(&self) -> DeviceId;
}

/// A device's long-term public key, as published in the device directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceKey(pub Vec<u8>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceEntry {
    pub device: DeviceId,
    pub key: DeviceKey,
    pub presence: Presence,
}

/// Every device of one account, with keys and presence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceSet(pub Vec<DeviceEntry>);

/// A durable deposit, and the expiry the server actually applied.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Deposit {
    pub pointer: Pointer,
    pub expires_at: Instant,
}

/// What the server did with a relay: forwarded it live, or decided the device
/// is offline and deposited it (M5).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RelayOutcome {
    Forwarded,
    Stored(Deposit),
}

/// Items taken from this device's mailbox, in cursor order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Batch(pub Vec<(Cursor, SealedEnvelope)>);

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
