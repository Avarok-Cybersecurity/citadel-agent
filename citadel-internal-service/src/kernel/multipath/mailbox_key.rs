//! The key this device publishes to its server's mailbox directory, signed as the SDK's
//! `PublishedMailboxKey`: by the account record's own signing key, under the certificate the
//! account's identity made for this device. Pure: the standing and the keys come in.
//!
//! A root signs with the identity key itself, which its own certificate certifies; a certified
//! device signs with its device key. Either way the server and every sender check it with
//! `PublishedMailboxKey::verify`, so a device without a certificate yet publishes nothing.

use crate::kernel::p2p_kex::standing::Standing;
use crate::kernel::p2p_kex::wake::own_certificate;
use citadel_multipath::path::DeviceKey;
use citadel_sdk::prelude::AccountSigningKey;
use citadel_user::device_cert_mailbox::PublishedMailboxKey;

/// `mailbox_key`, signed by `signing_key` as this device's (module docs).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the live messenger publishes it (R5)")
)]
pub(crate) fn published_mailbox_key(
    standing: Option<&Standing>,
    signing_key: &AccountSigningKey,
    mailbox_key: Vec<u8>,
) -> Result<DeviceKey, String> {
    let certificate = own_certificate(standing)?.clone();
    let identity_key = match standing {
        Some(Standing::Certified(device)) => device.identity_key.clone(),
        _ => signing_key.public_key(),
    };
    PublishedMailboxKey::sign(signing_key, &identity_key, certificate, mailbox_key)
        .to_bytes()
        .map(DeviceKey)
        .map_err(|err| format!("the mailbox key does not encode: {err}"))
}

#[cfg(test)]
#[path = "mailbox_key_tests.rs"]
mod tests;
