use super::*;
use crate::kernel::p2p_kex::standing::{CertifiedStanding, StandingBook, BOOK_FORMAT_V1};
use citadel_sdk::prelude::device_cert::DeviceId;
use citadel_user::device_cert_wake::{verify_wake_key, WakeKeyRefusal};

fn root() -> AccountSigningKey {
    AccountSigningKey::from_seed([1; 32])
}

fn wake(byte: u8) -> Vec<u8> {
    vec![byte; WAKE_KEY_LEN]
}

/// A root with no standing is the account's first device.
const FRESH: DeviceId = FIRST_DEVICE;

/// The first device becomes the root and certifies its own wake key: the certificate is the
/// one the workspace server will check a push registration against, and it passes there.
/// Control: certify with `None` as the digest in `certify` → `verify_wake_key` says NoWakeKey.
#[test]
fn the_primary_certifies_its_own_wake_key_and_the_server_check_accepts_it() {
    let (standing, certificate) = certify(None, &root(), &wake(5), 100).unwrap();
    assert_eq!(certificate.device_id, FRESH);
    assert_eq!(own_certificate(Some(&standing)).unwrap(), &certificate);
    verify_wake_key(&certificate, &root().public_key(), None, &FRESH, &wake(5))
        .expect("the wake key the root certified");
}

/// A wake key the root never certified is refused by the server's check.
/// Control: make `certify` vouch for `wake_key_digest(&[6; WAKE_KEY_LEN])` whatever it was
/// given → the certificate names wake(6), which the check then accepts.
#[test]
fn an_uncertified_wake_key_is_refused() {
    let (_, certificate) = certify(None, &root(), &wake(5), 100).unwrap();
    assert_eq!(
        verify_wake_key(&certificate, &root().public_key(), None, &FRESH, &wake(6)),
        Err(WakeKeyRefusal::OtherWakeKey)
    );
}

/// Only the root certifies: a certified device's request is refused, and changes nothing.
/// Control: let `certify` accept `Standing::Certified` (treat it as the first device) → Ok.
#[test]
fn a_certified_device_cannot_certify_a_wake_key() {
    let (_, certificate) = certify(None, &root(), &wake(5), 100).unwrap();
    let device = Standing::Certified(CertifiedStanding {
        label: "phone".into(),
        identity_key: root().public_key(),
        certificate,
        revocations: None,
    });
    let refused = certify(
        Some(&device),
        &AccountSigningKey::from_seed([2; 32]),
        &wake(7),
        1,
    );
    assert_eq!(refused.unwrap_err(), ONLY_THE_PRIMARY);
}

/// Re-certifying keeps the root's device id: the server knows this device by it.
#[test]
fn re_certifying_keeps_the_device_id() {
    let (standing, _) = certify(None, &root(), &wake(5), 100).unwrap();
    let (_, again) = certify(Some(&standing), &root(), &wake(6), 200).unwrap();
    assert_eq!(again.device_id, FRESH);
}

/// A primary that never certified a wake key has no certificate to hand out.
#[test]
fn no_certificate_before_one_is_issued() {
    assert!(own_certificate(None).is_err());
    let first = Standing::Identity(IdentityStanding::first_device(FRESH));
    assert!(own_certificate(Some(&first)).is_err());
}

/// Garbage and wrong-length keys never reach a certificate.
/// Control: drop the length check in `wake_key` → the short key is accepted.
#[test]
fn only_an_ml_kem_768_public_key_is_a_wake_key() {
    assert!(wake_key("not base64url!").is_err());
    assert!(wake_key(&base64url_encode(&[1; 32])).is_err());
    assert_eq!(wake_key(&base64url_encode(&wake(3))).unwrap(), wake(3));
    assert_eq!(offered_digest(None).unwrap(), None);
    assert_eq!(
        offered_digest(Some(&base64url_encode(&wake(3)))).unwrap(),
        Some(wake_key_digest(&wake(3)))
    );
}

/// The certificate crosses the page as base64url bincode and reads back the same.
#[test]
fn the_certificate_round_trips_through_its_wire_text() {
    let (_, certificate) = certify(None, &root(), &wake(5), 100).unwrap();
    let bytes = base64url_decode(&encode_certificate(&certificate).unwrap()).unwrap();
    let back: DeviceCertificate = bincode2::deserialize(&bytes).unwrap();
    assert_eq!(back, certificate);
}

/// A format-2 book keeps the root's own certificate across a save and a load.
/// Control: write `BOOK_FORMAT_V1` in `encode` → decode reads it as format 1 and fails.
#[test]
fn the_book_keeps_the_roots_own_certificate() {
    let (standing, _) = certify(None, &root(), &wake(5), 100).unwrap();
    let mut book = StandingBook::default();
    book.set(7, standing.clone());
    let read = StandingBook::decode(&book.encode().unwrap()).unwrap();
    assert_eq!(read.get(7), Some(&standing));
    assert_ne!(book.encode().unwrap()[0], BOOK_FORMAT_V1);
}
