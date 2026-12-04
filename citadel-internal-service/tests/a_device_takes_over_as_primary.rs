//! A new device becomes the account's primary by QR pairing (a handover), end to end: the old
//! primary, the new device and a peer, with an in-process server.
//!
//! - The new device signs in with no password as the primary: it holds the root, and the peer
//!   that pinned the identity sees it verified with no changed key.
//!   Control: skip `install_account_key` for the handed root (requests/device_pairing/enrol.rs)
//!   → the new device signs with its device key as the identity, a changed key.
//! - Told the new device joined, the old primary gives up the root and signs as a certified
//!   device of the same identity: still verified at the peer, and it can no longer revoke.
//!   Control: skip `install_account_key` in `complete` (requests/device_pairing/handover.rs)
//!   → it signs with the root as a device its certificate does not name, and is refused.

#[allow(dead_code)]
#[path = "identity_support/mod.rs"]
mod identity;
#[allow(dead_code)]
#[path = "device_pairing_support/mod.rs"]
mod pairing;
#[allow(dead_code)]
#[path = "server_host_support/mod.rs"]
mod support;

use citadel_internal_service_test_common as common;
use citadel_internal_service_types::{DeviceRole, InternalServiceRequest, InternalServiceResponse};
use identity::p2p::*;
use identity::*;
use pairing::*;
use parking_lot::Mutex;
use std::error::Error;
use std::sync::Arc;
use uuid::Uuid;

fn request_id(request: &InternalServiceRequest) -> Uuid {
    match request {
        InternalServiceRequest::Connect { request_id, .. }
        | InternalServiceRequest::DeviceJoinGrant { request_id, .. } => *request_id,
        _ => unreachable!(),
    }
}

async fn sign_back_in(end: &mut End, server: &str) -> Result<(), Box<dyn Error>> {
    let back = sign_in(server, "alice", Some(support::PASSWORD));
    let id = request_id(&back);
    common::send(&mut end.sink, back).await?;
    end.cid = signed_in(&mut end.stream, id).await??.cid;
    Ok(())
}

#[tokio::test]
async fn a_handover_makes_the_new_device_the_primary_under_the_same_identity(
) -> Result<(), Box<dyn Error>> {
    common::setup_log();
    let server = spawn_challenge_server(None, Arc::new(Mutex::new([43; 32]))).await?;
    let (agent_a, _a) = spawn_identity_agent(&support::temp_store()).await?;
    let (agent_b, _b) = spawn_identity_agent(&support::temp_store()).await?;
    let (agent_c, _c) = spawn_identity_agent(&support::temp_store()).await?;
    let mut alice = password_end(agent_a, &server, "alice").await?;
    let mut bob = password_end(agent_c, &server, "bob").await?;
    peer_register(&mut alice, &mut bob).await?;
    let alice_fp = own_fingerprint(&mut alice, bob.cid).await?;
    let [_, at_bob] = connect(&mut alice, &mut bob).await?;
    assert_eq!(at_bob, verified(&alice_fp));

    let (sink, stream) = open(agent_b).await?;
    let mut phone = End {
        sink,
        stream,
        cid: 0,
    };
    let drop_box = DropBox::default();
    let (join_id, approve_id, _, _) = answered(&mut alice, &mut phone, &drop_box, true).await?;
    let confirm = join_confirm(join_id, true);
    ask(&mut phone.sink, &mut phone.stream, confirm, confirmed).await??;
    let confirm = approve_confirm(alice.cid, approve_id, true);
    let grant = ask(&mut alice.sink, &mut alice.stream, confirm, granted).await??;
    disconnect(&mut alice.sink, &mut alice.stream, alice.cid).await?;

    let join = join_grant(join_id, grant.grant_b64);
    let join_request = request_id(&join);
    let joined = ask(&mut phone.sink, &mut phone.stream, join, |r| match r {
        InternalServiceResponse::DeviceJoined(j) => Some(j),
        _ => None,
    })
    .await??;
    assert!(joined.primary, "the grant handed the root over");
    phone.cid = signed_in(&mut phone.stream, join_request).await??.cid;
    assert_eq!(standing(&mut phone).await?, DeviceRole::Primary);
    let [_, at_bob] = connect(&mut phone, &mut bob).await?;
    assert_eq!(
        at_bob,
        verified(&alice_fp),
        "the new primary is the identity"
    );
    disconnect(&mut phone.sink, &mut phone.stream, phone.cid).await?;

    // The old primary learns the new device joined, and gives up the root.
    sign_back_in(&mut alice, &server.addr).await?;
    let complete = InternalServiceRequest::DeviceHandoverComplete {
        request_id: Uuid::new_v4(),
        cid: alice.cid,
        pairing_id: approve_id,
    };
    let handed = ask(&mut alice.sink, &mut alice.stream, complete, |r| match r {
        InternalServiceResponse::DeviceHandedOver(h) => Some(h),
        _ => None,
    })
    .await??;
    assert_eq!(standing(&mut alice).await?, DeviceRole::Certified);
    let [_, at_bob] = connect(&mut alice, &mut bob).await?;
    assert_eq!(at_bob, verified(&alice_fp), "a device of the same identity");

    let again = InternalServiceRequest::DeviceHandoverComplete {
        request_id: Uuid::new_v4(),
        cid: alice.cid,
        pairing_id: approve_id,
    };
    let twice = ask(&mut alice.sink, &mut alice.stream, again, |_| None::<()>).await?;
    assert!(twice.is_err(), "handed over twice");
    let revoke = InternalServiceRequest::RevokeAccountDevice {
        request_id: Uuid::new_v4(),
        cid: alice.cid,
        device_id_hex: handed.device_id_hex,
    };
    let refused = ask(&mut alice.sink, &mut alice.stream, revoke, |_| None::<()>).await?;
    assert!(refused.is_err(), "a certified device revoked");
    Ok(())
}
