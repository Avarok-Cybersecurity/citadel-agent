//! R3 over the real C2S channel: a Citadel server hosts the mailbox service on
//! each session, and two clients' messengers speak to it through
//! `C2sServerPath`. Bob signs out, and is offline while Alice sends; he signs in
//! again under the same CID and receives everything once, in order. A crash
//! between take and commit (his client killed, never signing out) re-delivers.
//!
//! Control: commit right after the take, before the crash, as an app that
//! commits before it saved would → the server holds nothing to re-deliver.

#[allow(dead_code)]
mod mailbox_support;

use citadel_internal_service_test_common as common;
use citadel_multipath::memory::MemOutboxStore;
use citadel_multipath::memory::{key_of, MemAccountState, MemClock, MemCrypto, MemEnv, MemLink};
use citadel_multipath::messenger::{Limits, Messenger, SendOpts};
use citadel_multipath::outbox::RetryPolicy;
use citadel_sdk::prelude::BackendType;
use mailbox_support::{
    client_backend, service, sign_in, until_offline, MailboxKernel, Path, Session,
};
use tokio::sync::oneshot;

/// Test values: retries far apart so nothing resends mid-test.
const LIMITS: Limits = Limits {
    retry: RetryPolicy {
        first_ms: 600_000,
        max_ms: 600_000,
    },
    outbox_cap: 1024,
    max_recipients: 64,
    outbox_bytes_cap: 1 << 24,
    inbox_cap: 1024,
    take_batch: 2,
    commit_attempts: 8,
};

type Node = Messenger<Path, MemLink, MemAccountState, MemCrypto, MemEnv, MemOutboxStore>;

async fn open(
    s: Session,
    account: &MemAccountState,
    store: &MemOutboxStore,
    stream: u32,
) -> (Node, Open) {
    let env = MemEnv::new(MemClock::default(), stream);
    let node = Messenger::open(
        LIMITS,
        s.path,
        account.clone(),
        MemCrypto(s.device),
        env,
        store.clone(),
    )
    .await
    .expect("open");
    (
        node,
        Open {
            _held: s.close,
            node: s.node,
        },
    )
}

/// An open session: dropping `_held` signs it out, aborting `node` is a crash.
struct Open {
    _held: oneshot::Sender<()>,
    node: tokio::task::JoinHandle<()>,
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_offline_receives_its_mailbox_once_in_order_and_a_crash_redelivers() {
    citadel_sdk::logging::setup_log();
    let svc = service();
    let run = uuid::Uuid::new_v4().to_string();
    let (server, addr) =
        common::server_test_node_skip_cert_verification(MailboxKernel(svc.clone()), |_| {});
    tokio::spawn(server);

    let mut bob = sign_in(addr, &run, "bob-r3", true).await;
    let bob_device = bob.device;
    bob.path
        .publish(key_of(bob_device))
        .await
        .expect("bob publishes his key");
    let _ = bob.close.send(());
    until_offline(&svc, bob_device).await;

    let alice = sign_in(addr, &run, "alice-r3", true).await;
    let (mut alice, _alice_open) = open(
        alice,
        &MemAccountState::default(),
        &MemOutboxStore::default(),
        1,
    )
    .await;
    for body in [&b"one"[..], b"two", b"three", b"four", b"five"] {
        alice
            .send(bob_device.cid, body, SendOpts { ttl: None })
            .await
            .expect("send");
    }
    assert_eq!(
        svc.store.len(bob_device).unwrap(),
        5,
        "bob was offline: all five deposited"
    );

    let (bob_account, bob_store) = (MemAccountState::default(), MemOutboxStore::default());
    let again = sign_in(addr, &run, "bob-r3", false).await;
    assert_eq!(again.device, bob_device, "a login keeps the CID");
    let (mut bob, bob_open) = open(again, &bob_account, &bob_store, 2).await;
    let taken = bob.fetch_mailbox().await.expect("take");
    let bodies: Vec<Vec<u8>> = taken.received.iter().map(|r| r.body.clone()).collect();
    assert_eq!(
        bodies,
        [&b"one"[..], b"two", b"three", b"four", b"five"].map(|b| b.to_vec())
    );
    // Crash between take and commit: the client is killed, and never signs out.
    drop(bob);
    bob_open.node.abort();
    let _killed = bob_open.node.await;
    assert_eq!(
        svc.store.len(bob_device).unwrap(),
        5,
        "nothing acked before commit"
    );

    let (mut bob, _bob_open) = open(
        sign_in(addr, &run, "bob-r3", false).await,
        &bob_account,
        &bob_store,
        3,
    )
    .await;
    let redelivered = bob.fetch_mailbox().await.expect("take again");
    let seqs: Vec<u64> = redelivered.received.iter().map(|r| r.seq.0).collect();
    assert_eq!(seqs, [1, 2, 3, 4, 5], "re-delivered once each, in order");
    bob.commit(&redelivered.received).await.expect("commit");
    assert_eq!(
        svc.store.len(bob_device).unwrap(),
        0,
        "acked once committed"
    );
    assert!(
        bob.fetch_mailbox().await.expect("take").received.is_empty(),
        "never twice"
    );
    for user in ["alice-r3", "bob-r3"] {
        if let BackendType::Filesystem(dir) = client_backend(user, &run) {
            std::fs::remove_dir_all(dir).expect("remove the client's account directory");
        }
    }
}
