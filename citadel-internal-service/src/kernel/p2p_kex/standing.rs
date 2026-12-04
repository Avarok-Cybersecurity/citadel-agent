//! What each account is on this device: the holder of its identity root, or a device the root
//! certified. Pure: no I/O; `standings.rs` persists it beside the pin book.
//!
//! The key a session signs with is always the account record's own (the SDK's
//! `AccountManager::p2p_signing_key`). Standing decides only what it signs AS:
//! - no record: the account's first device, whose own key is the identity. This is the rule for
//!   every account from before devices, stated here rather than defaulted: `sign` takes
//!   `Option<&Standing>` and names the case;
//! - `Identity`: the same, plus what the root has issued: the revocation list, the devices it
//!   approved, and the pairing offers it answered;
//! - `Certified`: the key is a device key; it signs as a device of `identity_key` under
//!   `certificate` (kex v2), carrying the freshest list it knows.

use citadel_sdk::prelude::device_cert::{
    DeviceCertError, DeviceCertificate, DeviceId, RevocationList,
};
use citadel_sdk::prelude::device_pairing::UsedOffers;
use citadel_sdk::prelude::{AccountSigningKey, KexAuth};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "standing_tests.rs"]
mod tests;

/// A device the identity root certified.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ApprovedDevice {
    pub(crate) certificate: DeviceCertificate,
    pub(crate) label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct IdentityStanding {
    /// The list the root last signed; `None` until it revoked anything.
    pub(crate) revocations: Option<RevocationList>,
    pub(crate) devices: Vec<ApprovedDevice>,
    pub(crate) used_offers: UsedOffers,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CertifiedStanding {
    /// What the person called this device when it joined.
    pub(crate) label: String,
    pub(crate) identity_key: Vec<u8>,
    pub(crate) certificate: DeviceCertificate,
    pub(crate) revocations: Option<RevocationList>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Standing {
    Identity(IdentityStanding),
    Certified(CertifiedStanding),
}

impl IdentityStanding {
    /// What a first device becomes when it first acts as the root.
    pub(crate) fn first_device() -> Self {
        Self {
            revocations: None,
            devices: Vec::new(),
            used_offers: UsedOffers::none(),
        }
    }

    /// The epoch of the root's current list: 0 before it ever signed one, which is the epoch
    /// every certificate issued before then names.
    pub(crate) fn epoch(&self) -> u64 {
        self.revocations.as_ref().map_or(0, |list| list.epoch)
    }

    pub(crate) fn is_revoked(&self, device_id: &DeviceId) -> bool {
        self.revocations
            .as_ref()
            .is_some_and(|list| list.revokes(device_id))
    }

    /// The approved devices not revoked.
    pub(crate) fn live_devices(&self) -> impl Iterator<Item = &ApprovedDevice> {
        self.devices
            .iter()
            .filter(|device| !self.is_revoked(&device.certificate.device_id))
    }

    /// A new list, one epoch on, revoking `device_id` as well. Refuses a device the root never
    /// approved, and one already revoked: a revoke changes something or is refused.
    pub(crate) fn revoke(
        &self,
        root: &AccountSigningKey,
        device_id: DeviceId,
    ) -> Result<RevocationList, RevokeRefused> {
        if !self
            .devices
            .iter()
            .any(|device| device.certificate.device_id == device_id)
        {
            return Err(RevokeRefused::NotApproved);
        }
        if self.is_revoked(&device_id) {
            return Err(RevokeRefused::AlreadyRevoked);
        }
        let mut revoked = self
            .revocations
            .as_ref()
            .map(|list| list.revoked.clone())
            .unwrap_or_default();
        revoked.push(device_id);
        RevocationList::issue(root, self.epoch() + 1, revoked).map_err(RevokeRefused::List)
    }
}

impl CertifiedStanding {
    /// Whether the identity's list known here revokes this device.
    pub(crate) fn revoked(&self) -> bool {
        self.revocations
            .as_ref()
            .is_some_and(|list| list.revokes(&self.certificate.device_id))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RevokeRefused {
    NotApproved,
    AlreadyRevoked,
    List(DeviceCertError),
}

impl std::fmt::Display for RevokeRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotApproved => write!(f, "this identity never approved that device"),
            Self::AlreadyRevoked => write!(f, "that device is already revoked"),
            Self::List(err) => write!(f, "the revocation list was not signed: {err}"),
        }
    }
}

/// How `key` signs a key-exchange stage, by the account's standing here.
pub(crate) fn sign(standing: Option<&Standing>, key: &AccountSigningKey, body: &[u8]) -> KexAuth {
    match standing {
        None => KexAuth::sign_with(key, None, body),
        Some(Standing::Identity(identity)) => {
            KexAuth::sign_with(key, identity.revocations.clone(), body)
        }
        Some(Standing::Certified(device)) => KexAuth::sign_as_device(
            key,
            device.identity_key.clone(),
            device.certificate.clone(),
            device.revocations.clone(),
            body,
        ),
    }
}

/// Every account's standing on this device, by CID.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StandingBook {
    accounts: BTreeMap<u64, Standing>,
}

impl StandingBook {
    pub(crate) fn get(&self, cid: u64) -> Option<&Standing> {
        self.accounts.get(&cid)
    }

    pub(crate) fn set(&mut self, cid: u64, standing: Standing) {
        let _ = self.accounts.insert(cid, standing);
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_else(|_| unreachable!("standings always encode"))
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes)
            .map_err(|err| format!("the stored device standings do not parse: {err}"))
    }
}
