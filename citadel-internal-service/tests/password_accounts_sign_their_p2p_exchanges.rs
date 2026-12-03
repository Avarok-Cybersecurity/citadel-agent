//! Accounts signed in with a typed password sign their P2P key exchanges with their account's
//! key whenever their agent holds an unlocked identity, through a real in-process server and the
//! UI's request protocol.
//!
//! - Two password accounts on agents with identities connect Verified at both ends, each naming
//!   the other's per-account key, which is not the identity's own key.
//!   Control: skip `account_signer::attach` in the `Connect` handler → both ends are unverified.
//! - A session that signed in while its identity was locked has no key; unlocking gives it one,
//!   and the next connection is Verified under it.
//!   Control: skip `attach_all` after an unlock in `requests/identity/mod.rs` → the session still
//!   has no key after the unlock.

#[allow(dead_code)]
#[path = "identity_support/mod.rs"]
mod identity;
#[allow(dead_code)]
#[path = "server_host_support/mod.rs"]
mod support;

use citadel_identity::{fingerprint_grouped, Identity};
use citadel_internal_service_test_common as common;
use identity::p2p::*;
use identity::*;
use parking_lot::Mutex;
use std::error::Error;
use std::sync::Arc;

const ALICE_SEED: [u8; 32] = [51; 32];
const BOB_SEED: [u8; 32] = [52; 32];

/// A password account `username` on `server`, its agent holding the identity of `seed`.
async fn password_end(
    agent: std::net::SocketAddr,
    server: &ChallengeServer,
    username: &str,
    seed: &[u8; 32],
) -> Result<End, Box<dyn Error>> {
    let (mut sink, mut stream) = open(agent).await?;
    import_identity(&mut sink, &mut stream, seed).await?;
    let cid = support::register(&mut sink, &mut stream, &server.addr, username).await??;
    Ok(End { sink, stream, cid })
}

#[tokio::test]
async fn two_password_accounts_verify_each_other_under_their_account_keys(
) -> Result<(), Box<dyn Error>> {
    common::setup_log();
    let server = spawn_challenge_server(None, Arc::new(Mutex::new([53; 32]))).await?;
    let (agent_a, _a) = spawn_identity_agent(&support::temp_store()).await?;
    let (agent_b, _b) = spawn_identity_agent(&support::temp_store()).await?;
    let mut alice = password_end(agent_a, &server, "pw_alice", &ALICE_SEED).await?;
    let mut bob = password_end(agent_b, &server, "pw_bob", &BOB_SEED).await?;
    let alice_fp = account_fp(&ALICE_SEED, &server.addr, "pw_alice");
    let bob_fp = account_fp(&BOB_SEED, &server.addr, "pw_bob");
    let alice_root = fingerprint_grouped(Identity::from_seed(&ALICE_SEED).public_key());
    assert_ne!(
        alice_fp, alice_root,
        "the account key is not the identity key"
    );

    assert_eq!(
        own_fingerprint(&mut alice, bob.cid).await?,
        Some(alice_fp.clone())
    );
    assert_eq!(
        own_fingerprint(&mut bob, alice.cid).await?,
        Some(bob_fp.clone())
    );
    peer_register(&mut alice, &mut bob).await?;
    let [at_alice, at_bob] = connect(&mut alice, &mut bob).await?;
    assert_eq!(at_alice, verified(&bob_fp));
    assert_eq!(at_bob, verified(&alice_fp));
    Ok(())
}

#[tokio::test]
async fn a_session_signed_in_while_locked_gets_its_key_on_unlock() -> Result<(), Box<dyn Error>> {
    common::setup_log();
    let server = spawn_challenge_server(None, Arc::new(Mutex::new([54; 32]))).await?;
    let (agent_a, _a) = spawn_identity_agent(&support::temp_store()).await?;
    let (agent_b, _b) = spawn_identity_agent(&support::temp_store()).await?;
    let (mut sink, mut stream) = open(agent_a).await?;
    import_identity(&mut sink, &mut stream, &ALICE_SEED).await?;
    lock_identity(&mut sink, &mut stream).await?;
    let cid = support::register(&mut sink, &mut stream, &server.addr, "pw_alice").await??;
    let mut alice = End { sink, stream, cid };
    let mut bob = password_end(agent_b, &server, "pw_bob", &BOB_SEED).await?;

    assert_eq!(
        own_fingerprint(&mut alice, bob.cid).await?,
        None,
        "signed in while locked: no key yet"
    );
    unlock_identity(&mut alice.sink, &mut alice.stream).await?;
    let alice_fp = account_fp(&ALICE_SEED, &server.addr, "pw_alice");
    assert_eq!(
        own_fingerprint(&mut alice, bob.cid).await?,
        Some(alice_fp.clone())
    );

    peer_register(&mut alice, &mut bob).await?;
    let [_, at_bob] = connect(&mut alice, &mut bob).await?;
    assert_eq!(at_bob, verified(&alice_fp));
    Ok(())
}
