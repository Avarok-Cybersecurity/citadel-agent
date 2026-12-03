//! The account's signature over a P2P key exchange (the SDK's `proto::peer::kex_auth`): each
//! end signs its stage's transcript, and the other end checks it against the key it pinned for
//! the account. The SDK builds the transcript body; this signs `"citadel-p2p-kex-v1" ‖ 0x00 ‖ body`.
//!
//! The key is the account's, derived from the identity (`identity.rs`): every device holding the
//! identity derives the same key for an account, so a peer's pin holds on all of them, and two
//! accounts of one identity have unrelated keys, so peers on two servers cannot link them.
//!
//! [`P2pKexSigner`] holds the signing key alone, not the password key, so a signed-in session
//! can keep it for as long as the session lasts without keeping what derives its passwords.

use crate::codec::{domain_separated, hmac_sha3_256};
use crate::domain::CanonicalDomain;
use crate::identity::Identity;
use crate::keys::{fingerprint, MlDsa65Pk, Signer};
use std::fmt;
use zeroize::Zeroizing;

/// The domain of every P2P key-exchange signature; the SDK's `KEX_TRANSCRIPT_DOMAIN`.
pub const P2P_KEX_DOMAIN: &[u8] = b"citadel-p2p-kex-v1";
/// The domain an account's P2P key is derived under, from the identity's P2P sub-key.
pub const ACCOUNT_P2P_KEY_DOMAIN: &[u8] = b"citadel-p2p-account-key-v1";

/// An account's P2P key, able to sign P2P key-exchange transcripts and nothing else.
#[derive(Clone)]
pub struct P2pKexSigner(Signer);

impl fmt::Debug for P2pKexSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "P2pKexSigner({})", fingerprint(self.0.pk()))
    }
}

impl P2pKexSigner {
    pub fn public_key(&self) -> &MlDsa65Pk {
        self.0.pk()
    }

    /// ML-DSA-65 (pure, empty context) over `P2P_KEX_DOMAIN ‖ 0x00 ‖ body`.
    pub fn sign(&self, body: &[u8]) -> Vec<u8> {
        self.0.sign(&domain_separated(P2P_KEX_DOMAIN, body))
    }
}

impl Identity {
    /// The P2P key-exchange signer of `username` on `domain`:
    /// `KeyGen(HMAC-SHA3-256(k_p2p, ACCOUNT_P2P_KEY_DOMAIN ‖ 0x00 ‖ domain ‖ 0x00 ‖ username))`.
    pub fn account_p2p_signer(&self, domain: &CanonicalDomain, username: &str) -> P2pKexSigner {
        let xi = Zeroizing::new(hmac_sha3_256(
            &self.k_p2p[..],
            &[
                ACCOUNT_P2P_KEY_DOMAIN,
                &[0],
                domain.as_str().as_bytes(),
                &[0],
                username.as_bytes(),
            ],
        ));
        P2pKexSigner(Signer::from_xi(&xi))
    }
}

#[cfg(test)]
mod tests {
    //! Control: derive from the identity's root signer (`self.signer.clone()`) instead → the
    //! known answer, the per-account and the not-the-root tests go red.
    use super::*;
    use crate::canonical_domain;
    use crate::keys::verify;

    fn signer(seed: u8, domain: &str, username: &str) -> P2pKexSigner {
        Identity::from_seed(&[seed; 32])
            .account_p2p_signer(&canonical_domain(domain).unwrap(), username)
    }

    /// `xi_acct` computed outside this crate (Python `hmac` + `hashlib.sha3_256`) from the
    /// documented derivation, for seed `[7; 32]`, `acme.example`, `alice@acme.example`.
    const XI_ACCT: &str = "61800174051247d4e67e32aef6ce16fd295c76f118cc95f0a07003d7c3370696";

    #[test]
    fn the_account_key_is_the_known_answer() {
        let key = signer(7, "acme.example", "alice@acme.example");
        let xi: [u8; 32] = (0..32)
            .map(|at| u8::from_str_radix(&XI_ACCT[at * 2..at * 2 + 2], 16).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(key.public_key(), Signer::from_xi(&xi).pk());
        assert_eq!(fingerprint(key.public_key()), "s2tiqasvtzrm7442");
    }

    #[test]
    fn the_same_account_derives_the_same_key_on_every_device() {
        let here = signer(7, "acme.example", "alice");
        let there = signer(7, "acme.example", "alice");
        assert_eq!(here.public_key(), there.public_key());
    }

    #[test]
    fn each_account_has_its_own_key_and_none_is_the_identity_key() {
        let identity = Identity::from_seed(&[7; 32]);
        let keys = [
            signer(7, "acme.example", "alice"),
            signer(7, "acme.example", "alice2"),
            signer(7, "other.example", "alice"),
            signer(8, "acme.example", "alice"),
        ];
        for (at, key) in keys.iter().enumerate() {
            assert_ne!(key.public_key(), identity.public_key(), "key {at}");
            for other in &keys[at + 1..] {
                assert_ne!(key.public_key(), other.public_key(), "key {at}");
            }
        }
    }

    #[test]
    fn a_transcript_signature_is_made_under_its_own_domain_by_the_account_key() {
        let signer = signer(7, "acme.example", "alice");
        let signature = signer.sign(b"body");
        let message = domain_separated(P2P_KEX_DOMAIN, b"body");
        assert_eq!(verify(signer.public_key(), &message, &signature), Ok(()));
        assert!(verify(signer.public_key(), b"body", &signature).is_err());
        let other = domain_separated(crate::BINDING_DOMAIN, b"body");
        assert!(verify(signer.public_key(), &other, &signature).is_err());
    }
}
