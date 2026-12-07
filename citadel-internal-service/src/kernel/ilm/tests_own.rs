//! An account's own devices: what one device sends to a peer reaches the account's other
//! devices too, over the account's mailbox, as a message the account sent.

use super::mailbox::FakeMailbox;
use super::*;

const PHONE: DeviceId = [2; 16];

/// Alice's laptop, linked to Bob, and Bob. The laptop shares Alice's mailbox with `mailbox`'s
/// other devices.
fn laptop_and_bob(mailbox: &Arc<FakeMailbox>) -> (Account, Account) {
    let laptop = device(ALICE, BOB, FIRST_DEVICE, mailbox.clone());
    let bob = account(BOB, ALICE);
    *laptop.io.peer_registry.lock() = Arc::downgrade(&bob.registry);
    *bob.io.peer_registry.lock() = Arc::downgrade(&laptop.registry);
    (laptop, bob)
}

/// Alice's phone: no link to Bob, only her mailbox.
fn phone(mailbox: &Arc<FakeMailbox>) -> Account {
    device(ALICE, BOB, PHONE, mailbox.clone())
}

/// Controls, each failing this test:
/// - name no account in the deposit (`about: None` in transport.rs) → the copy reads as one to
///   Alice herself;
/// - make `local_id` the first device → the phone passes over every frame meant for it;
/// - have `AgentDelivery` hand an own copy to `deliver` → it reads as a message to Alice.
#[tokio::test]
async fn what_one_device_sends_reaches_the_others_once_in_order_as_sent() {
    let mailbox = Arc::new(FakeMailbox::default());
    let (laptop, mut bob) = laptop_and_bob(&mailbox);
    let mut phone = phone(&mailbox);
    let (l, _b, _p) = (host(&laptop).await, host(&bob).await, host(&phone).await);

    for body in [b"one".as_slice(), b"two", b"three"] {
        send(&l, BOB, body).await;
    }
    for expected in [b"one".as_slice(), b"two", b"three"] {
        assert_eq!(next(&mut bob.delivered).await.message, expected);
        let copy = next(&mut phone.own_copies).await;
        assert_eq!(copy.message, expected, "out of order or altered");
        assert_eq!(
            (copy.cid, copy.peer_cid),
            (ALICE, BOB),
            "not recorded as sent to Bob"
        );
    }
    assert!(
        citadel_io::time::timeout(Duration::from_millis(1500), phone.own_copies.recv())
            .await
            .is_err(),
        "a copy arrived twice"
    );
    assert!(
        phone.delivered.try_recv().is_err(),
        "a copy was taken for a message to Alice"
    );
}

/// A device enrolled while a message still waits for Bob gets its copy once the laptop next
/// fetches its own listing. Control: have the roster task never fetch an account again
/// (`fetched.clear()` removed in roster_io.rs) → the phone gets nothing.
#[tokio::test]
async fn a_device_added_later_gets_what_is_still_waiting() {
    let mailbox = Arc::new(FakeMailbox::default());
    let (laptop, bob) = laptop_and_bob(&mailbox);
    let l = host(&laptop).await;
    host(&bob).await;
    bob.io.accepts.store(false, Ordering::SeqCst);
    send(&l, BOB, b"while bob is away").await;
    // The laptop has fetched its own listing, which names no other device yet.
    let mut listed = false;
    for _ in 0..100 {
        let stored = laptop
            .io
            .store
            .lock()
            .get(&format!("ilm_rosters-{ALICE}"))
            .cloned();
        let rosters: Option<HashMap<u64, super::roster::Roster>> =
            stored.and_then(|bytes| bincode2::deserialize(&bytes).ok());
        if rosters.is_some_and(|r| r.get(&ALICE).is_some_and(|own| own.listed.is_some())) {
            listed = true;
            break;
        }
        citadel_io::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        listed,
        "precondition: the laptop never fetched its own listing"
    );

    let mut phone = phone(&mailbox);
    host(&phone).await;
    let copy = next(&mut phone.own_copies).await;
    assert_eq!(copy.message, b"while bob is away");
}

/// What the laptop learned about its conversation with Bob reaches the phone, about Bob, and
/// never Bob. Control: have `IlmHost::to_own_devices` send to Bob's account → Bob receives it.
#[tokio::test]
async fn a_status_for_the_other_devices_reaches_them_and_not_the_peer() {
    let mailbox = Arc::new(FakeMailbox::default());
    let (laptop, mut bob) = laptop_and_bob(&mailbox);
    let mut phone = phone(&mailbox);
    let (l, _b, _p) = (host(&laptop).await, host(&bob).await, host(&phone).await);

    l.to_own_devices(BOB, b"delivered".to_vec())
        .await
        .expect("ILM takes it");
    let copy = next(&mut phone.own_copies).await;
    assert_eq!(
        (copy.message.as_slice(), copy.peer_cid),
        (b"delivered".as_slice(), BOB)
    );
    assert!(
        citadel_io::time::timeout(Duration::from_millis(1500), bob.delivered.recv())
            .await
            .is_err(),
        "the peer was sent what was for the account's own devices"
    );
}
