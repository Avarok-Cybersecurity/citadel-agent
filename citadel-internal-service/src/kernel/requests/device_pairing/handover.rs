//! `DeviceHandoverComplete`, on the old primary: the new device joined with the root, so this
//! device gives it up and signs from now on as the certified device it prepared.

use super::now_s;
use crate::kernel::pairing::handover;
use crate::kernel::pairing::pending::Step;
use crate::kernel::CitadelWorkspaceService;
use citadel_internal_service_connector::io_interface::IOInterface;
use citadel_internal_service_types::{DeviceHandedOver, InternalServiceResponse};
use citadel_sdk::prelude::Ratchet;
use uuid::Uuid;

/// The standing changes first (saved), then the account key. If the key cannot be replaced,
/// the standing goes back: a primary's standing over a device key, or a device's standing over
/// the root, would sign as an identity it does not hold.
pub(super) async fn complete<T: IOInterface + Sync, R: Ratchet>(
    this: &CitadelWorkspaceService<T, R>,
    uuid: Uuid,
    cid: u64,
    pairing_id: Uuid,
    request_id: Uuid,
) -> Result<InternalServiceResponse, String> {
    let (pairing, _) = this.pairings.take(pairing_id, uuid, now_s()?)?;
    let Step::HandingOver {
        cid: handing_for,
        handing,
    } = pairing.step
    else {
        return Err("that pairing is not handing this account over".into());
    };
    if handing_for != cid {
        return Err("that pairing belongs to another account".into());
    }
    let identity_key = this.account_key(cid)?.public_key();
    let standings = this.device_standings()?;
    let previous = standings
        .change(cid, |standing| {
            let next = handover::hand_over(standing, identity_key, &handing)?;
            let previous = standing.cloned().ok_or(handover::NOT_HANDING)?;
            Ok::<_, String>((next, previous))
        })
        .await?;
    if let Err(err) = this
        .install_account_key(cid, handing.device_key.clone())
        .await
    {
        standings
            .change(cid, |_| Ok::<_, String>((previous, ())))
            .await?;
        return Err(err);
    }
    let device_id_hex = hex::encode(handing.certificate.device_id);
    citadel_sdk::logging::info!(target: "citadel", "[Devices] {cid}: handed the identity over; this device is now {device_id_hex}");
    Ok(InternalServiceResponse::DeviceHandedOver(
        DeviceHandedOver {
            cid,
            pairing_id,
            device_id_hex,
            request_id: Some(request_id),
        },
    ))
}
