//! Making the new device the primary, on the old primary. Pure.
//!
//! The old primary hands over the root and every device the root approved, and becomes a
//! certified device under a fresh key. It keeps the root until the new device reports that it
//! joined (`DeviceHandoverComplete`): a grant lost on the way loses nothing.

use crate::kernel::p2p_kex::standing::{ApprovedDevice, CertifiedStanding, Standing};
use crate::kernel::pairing::approve::ONLY_THE_PRIMARY;
use crate::kernel::pairing::codec::HandoverBlob;
use citadel_sdk::prelude::device_cert::DeviceCertificate;
use citadel_sdk::prelude::AccountSigningKey;

#[cfg(test)]
#[path = "handover_tests.rs"]
mod tests;

pub(crate) const NOT_HANDING: &str = "this device holds no identity to hand over";

/// What the old primary becomes once the new device has the root.
pub(crate) struct Handing {
    pub(crate) device_key: AccountSigningKey,
    pub(crate) certificate: DeviceCertificate,
    pub(crate) label: String,
}

/// The root and its devices for the grant, with this device among them as `label` under
/// `device_key` (its own device id on the server, so its sign-in is unchanged).
pub(crate) fn prepare(
    standing: Option<&Standing>,
    root: &AccountSigningKey,
    device_key: AccountSigningKey,
    label: String,
    now_s: u64,
) -> Result<(HandoverBlob, Handing), String> {
    let Some(Standing::Identity(identity)) = standing else {
        return Err(ONLY_THE_PRIMARY.into());
    };
    let certificate = DeviceCertificate::issue(
        root,
        identity.device_id,
        device_key.public_key(),
        now_s,
        identity.epoch(),
    )
    .map_err(|err| err.to_string())?;
    let mut devices = identity.devices.clone();
    devices.push(ApprovedDevice {
        certificate: certificate.clone(),
        label: label.clone(),
    });
    let blob = HandoverBlob {
        root: root.clone(),
        devices,
    };
    let handing = Handing {
        device_key,
        certificate,
        label,
    };
    Ok((blob, handing))
}

/// The old primary's next standing: a certified device of `identity_key`, carrying the root's
/// newest list. Refused on anything but the primary.
pub(crate) fn hand_over(
    standing: Option<&Standing>,
    identity_key: Vec<u8>,
    handing: &Handing,
) -> Result<Standing, String> {
    let Some(Standing::Identity(identity)) = standing else {
        return Err(ONLY_THE_PRIMARY.into());
    };
    Ok(Standing::Certified(CertifiedStanding {
        label: handing.label.clone(),
        identity_key,
        certificate: handing.certificate.clone(),
        revocations: identity.revocations.clone(),
    }))
}
