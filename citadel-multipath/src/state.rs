//! State, split by type (part 2.4, M1): what every device of an account
//! shares, and what only one device may hold.
//!
//! `Account` has no field that can hold key material and nothing in
//! `DeviceCrypto` returns any, so "same account, same state, minus crypto" is
//! enforced by the types rather than by care.

use crate::ids::{Cursor, DeviceId, Seq};
use crate::path::{DeviceKey, DeviceSet, SealedNotice};
use crate::wire::{Header, SealedEnvelope};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

/// Shared by every device of one account. No key material.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub devices: DeviceSet,
    /// Each device's mailbox position, acknowledged to the server.
    pub cursors: BTreeMap<DeviceId, Cursor>,
    /// Last seq assigned, per (this account's sending device, recipient device).
    pub send_seq: BTreeMap<(DeviceId, DeviceId), Seq>,
    /// Durable delivered frontier, per (this account's receiving device, sender device).
    pub delivered: BTreeMap<(DeviceId, DeviceId), Seq>,
    /// What the user has read, per (receiving device, sender device).
    pub read: BTreeMap<(DeviceId, DeviceId), Seq>,
    /// Acks a receiving device owes a sender device, up to this seq, until a path that reaches
    /// the sender sends them: the wake path keeps what it took with only the mailbox.
    pub owed_acks: BTreeMap<(DeviceId, DeviceId), Seq>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u64);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Versioned<T> {
    pub version: Version,
    pub value: T,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateError {
    /// Another device committed first. Load again and redo the change.
    Conflict,
    Io(alloc::string::String),
}

pub trait AccountState {
    async fn load(&self) -> Result<Versioned<Account>, StateError>;
    /// Compare-and-swap: `Conflict` if the stored version is not `expect`.
    async fn commit(&self, expect: Version, next: Account) -> Result<Version, StateError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CryptoError {
    /// Not sealed to this device, or altered in transit.
    Rejected,
    Malformed,
}

/// Per device, never shared: ratchets and this device's long-term key.
pub trait DeviceCrypto {
    fn device(&self) -> DeviceId;
    /// Seal `plain` to the device holding `to`, binding `header`.
    fn seal_for(
        &mut self,
        to: &DeviceKey,
        header: Header,
        plain: &[u8],
    ) -> Result<SealedEnvelope, CryptoError>;
    /// Open an envelope sealed to this device, checking its header binding.
    fn open(&mut self, env: &SealedEnvelope) -> Result<Vec<u8>, CryptoError>;
    /// Open a notice sealed to this device; the bytes are an encoded `Notice`.
    fn open_notice(&mut self, notice: &SealedNotice) -> Result<Vec<u8>, CryptoError>;
}
