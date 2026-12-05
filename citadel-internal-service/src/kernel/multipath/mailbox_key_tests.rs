//! What this device publishes verifies, as the server checks it, for a root and for a certified
//! device, and a device with no certificate publishes nothing.

use super::*;
use crate::kernel::p2p_kex::standing::{CertifiedStanding, IdentityStanding};
use citadel_sdk::prelude::device_cert::{DeviceCertificate, FIRST_DEVICE};

const KEY: &[u8] = b"this device's mailbox key";

fn root() -> AccountSigningKey {
    AccountSigningKey::from_seed([1; 32])
}

fn phone() -> AccountSigningKey {
    AccountSigningKey::from_seed([2; 32])
}

fn decoded(key: DeviceKey) -> PublishedMailboxKey {
    PublishedMailboxKey::from_bytes(&key.0).expect("a published key")
}

/// Control: sign with `root()` in the Certified arm's identity → the phone's key BadSignature.
#[test]
fn a_certified_devices_key_verifies_under_its_identity() {
    let certificate = DeviceCertificate::issue(&root(), [7; 16], phone().public_key(), 1, 0, None);
    let standing = Standing::Certified(CertifiedStanding {
        label: "phone".into(),
        identity_key: root().public_key(),
        certificate: certificate.expect("issued"),
        revocations: None,
    });
    let key = published_mailbox_key(Some(&standing), &phone(), KEY.to_vec()).expect("signed");
    let key = decoded(key);
    assert_eq!(key.verify(&root().public_key(), None, &[7; 16]), Ok(()));
    assert_eq!(key.mailbox_key, KEY);
}

#[test]
fn a_roots_key_verifies_under_its_own_identity() {
    let own = DeviceCertificate::issue(&root(), FIRST_DEVICE, root().public_key(), 1, 0, None);
    let standing = Standing::Identity(IdentityStanding {
        own_certificate: Some(own.expect("issued")),
        ..IdentityStanding::first_device(FIRST_DEVICE)
    });
    let key =
        decoded(published_mailbox_key(Some(&standing), &root(), KEY.to_vec()).expect("signed"));
    assert_eq!(
        key.verify(&root().public_key(), None, &FIRST_DEVICE),
        Ok(())
    );
}

#[test]
fn a_device_without_a_certificate_publishes_nothing() {
    assert!(published_mailbox_key(None, &root(), KEY.to_vec()).is_err());
    let bare = Standing::Identity(IdentityStanding::first_device(FIRST_DEVICE));
    assert!(published_mailbox_key(Some(&bare), &root(), KEY.to_vec()).is_err());
}

/// What a server's `max_key_bytes` must hold for an ML-KEM-768 mailbox key (1184 bytes).
#[test]
fn a_published_ml_kem_768_key_fits_in_twelve_kibibytes() {
    let own = DeviceCertificate::issue(
        &root(),
        FIRST_DEVICE,
        root().public_key(),
        1,
        0,
        Some([3; 32]),
    );
    let standing = Standing::Identity(IdentityStanding {
        own_certificate: Some(own.expect("issued")),
        ..IdentityStanding::first_device(FIRST_DEVICE)
    });
    let key = published_mailbox_key(Some(&standing), &root(), vec![0; 1184]).expect("signed");
    assert!(key.0.len() <= 12 * 1024, "{} bytes", key.0.len());
    println!(
        "a published ML-KEM-768 mailbox key is {} bytes",
        key.0.len()
    );
}
