//! The joining side of a pairing, on the new device: the offer, the short code, and opening the
//! grant into what this device becomes. Pure: the clock and the device key come in.
//!
//! A grant opens only after the person confirmed the codes here (`ConfirmedJoin`), only under
//! this pairing's keys, and only if the identity certified this device's own key. A handover's
//! root must be the identity the hello named.

use super::codec::{self, AccountBlob, OfferBlob};
use crate::kernel::p2p_kex::standing::{CertifiedStanding, IdentityStanding, Standing};
use citadel_sdk::prelude::device_pairing::{ConfirmedJoin, JoiningDevice, SealedGrant};
use citadel_sdk::prelude::AccountSigningKey;

#[cfg(test)]
#[path = "join_tests.rs"]
mod tests;

/// A new offer for `device_key`, and the blob the approver reads.
pub(crate) fn begin(
    device_key: AccountSigningKey,
    label: String,
    now_s: u64,
) -> Result<(JoiningDevice, OfferBlob), String> {
    let joining = JoiningDevice::new(device_key, now_s)
        .map_err(|err| format!("no offer could be made: {err}"))?;
    let offer = OfferBlob {
        offer: joining.offer().clone(),
        label,
    };
    Ok((joining, offer))
}

/// What an opened grant makes this device.
pub(crate) struct Opened {
    pub(crate) device_key: AccountSigningKey,
    pub(crate) device_id: citadel_sdk::prelude::device_cert::DeviceId,
    pub(crate) account: AccountBlob,
    pub(crate) standing: Standing,
    /// A handover's identity root: the account record's key from now on, in place of
    /// `device_key`, since the primary signs with the account key alone.
    pub(crate) root: Option<AccountSigningKey>,
}

impl Opened {
    pub(crate) fn primary(&self) -> bool {
        self.root.is_some()
    }
}

pub(crate) fn open(
    confirmed: ConfirmedJoin,
    grant: &[u8],
    label: String,
) -> Result<Opened, String> {
    let grant: SealedGrant = codec::decode(grant, "grant")?;
    let joined = confirmed
        .open(&grant)
        .map_err(|err| format!("the grant does not open here: {err}"))?;
    let mut account: AccountBlob = codec::decode(&joined.account, "grant's account")?;
    let device_id = joined.certificate.device_id;
    let (standing, root) = match account.handover.take() {
        None => (
            Standing::Certified(CertifiedStanding {
                label,
                identity_key: joined.identity_key,
                certificate: joined.certificate,
                revocations: joined.revocations,
            }),
            None,
        ),
        Some(handover) => {
            if handover.root.public_key() != joined.identity_key {
                return Err("the handed root is not the identity that approved this device".into());
            }
            let standing = Standing::Identity(IdentityStanding {
                revocations: joined.revocations,
                devices: handover.devices,
                ..IdentityStanding::first_device(device_id)
            });
            (standing, Some(handover.root))
        }
    };
    Ok(Opened {
        device_key: joined.device_key,
        device_id,
        account,
        standing,
        root,
    })
}
