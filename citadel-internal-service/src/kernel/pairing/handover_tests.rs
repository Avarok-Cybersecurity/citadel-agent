use super::*;
use crate::kernel::p2p_kex::standing::IdentityStanding;
use crate::kernel::pairing::approve::tests::root;

fn primary() -> Standing {
    Standing::Identity(IdentityStanding::first_device([0xAA; 16]))
}

/// The old primary is among the devices it hands over, under a fresh key the root certified
/// for its own device id; then it stands as that certified device of the same identity.
/// Control: certify `root.public_key()` in `prepare` → the old primary would sign as a device
/// with the root it gave away, and the key check fails.
#[test]
fn the_old_primary_becomes_a_certified_device_of_the_same_identity() {
    let fresh = AccountSigningKey::from_seed([3; 32]);
    let (blob, handing) =
        prepare(Some(&primary()), &root(), fresh.clone(), "laptop".into(), 9).unwrap();
    assert_eq!(blob.root.public_key(), root().public_key());
    assert_eq!(blob.devices.len(), 1);
    let certificate = &blob.devices[0].certificate;
    assert_eq!(certificate.device_id, [0xAA; 16]);
    assert_eq!(certificate.device_key, fresh.public_key());
    assert!(certificate.verify(&root().public_key()).is_ok());
    let next = hand_over(Some(&primary()), root().public_key(), &handing).unwrap();
    let Standing::Certified(device) = next else {
        panic!("certified")
    };
    assert_eq!(device.identity_key, root().public_key());
    assert_eq!(&device.certificate, certificate);
}

#[test]
fn only_the_primary_hands_over() {
    let fresh = AccountSigningKey::from_seed([3; 32]);
    assert!(prepare(None, &root(), fresh.clone(), "laptop".into(), 9).is_err());
    let (_, handing) = prepare(Some(&primary()), &root(), fresh, "laptop".into(), 9).unwrap();
    let certified = hand_over(Some(&primary()), root().public_key(), &handing).unwrap();
    assert!(hand_over(Some(&certified), root().public_key(), &handing).is_err());
    assert!(hand_over(None, root().public_key(), &handing).is_err());
}
