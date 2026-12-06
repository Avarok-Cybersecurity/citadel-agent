//! The owner's report, end to end over two accounts' conversation stores: "Sup?" accepted by
//! the sender's ILM, then let go of with no receipt (ILM's queue limit expired it while the peer
//! was away); later messages delivered; "Sup?" on one tick for good.

use super::super::engine::{store, Engine};
use super::super::engine_fake::*;
use super::super::kv::ConversationKv;
use super::super::outbox::outbox_key;
use super::super::redelivery::{MAX_REDELIVERIES, RECEIPT_GRACE_MS};
use citadel_internal_service_types::{MessageNotification, MessageStatus};
use std::sync::atomic::Ordering;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Hand everything `from` sent to `to`, as `to`'s agent read stream would.
async fn relay(from: &FakeAgent, from_cid: u64, to: &FakeAgent, to_cid: u64, engine: &Engine) {
    let frames: Vec<Vec<u8>> = std::mem::take(&mut *from.sent.lock());
    for message in frames {
        let n = MessageNotification {
            message,
            cid: to_cid,
            peer_cid: from_cid,
            request_id: None,
        };
        assert!(engine.delivered(to, n).await);
    }
}

async fn bob_has(bob: &FakeAgent) -> Vec<String> {
    let s = store(bob, PEER);
    let meta = s.load_metadata(ME).await.unwrap().unwrap();
    let mut texts = Vec::new();
    for n in 0..=meta.latest_page {
        let page = s.load_page(ME, n).await.unwrap().unwrap();
        texts.extend(page.messages.iter().map(|m| m.content.clone()));
    }
    texts
}

fn advance(agent: &FakeAgent, ms: u64) {
    agent.elapsed_ms.fetch_add(ms, Ordering::SeqCst);
}

/// Control: make `Engine::redeliver` return `Ok(false)` before sending and this fails at
/// "Sup? reached the peer" -- the message stays `sent`, never stored by the peer.
#[tokio::test]
async fn a_message_ilm_let_go_of_without_a_receipt_is_delivered_once_and_in_order() {
    let (alice, bob) = (FakeAgent::with_window(), FakeAgent::with_window());
    let (to_alice, to_bob) = (Engine::default(), Engine::default());

    to_alice
        .send(&alice, ME, PEER, outgoing("Sup?"))
        .await
        .unwrap();
    assert_eq!(status_of(&alice, "id-0").await, Some(MessageStatus::Sent));
    alice.sent.lock().clear(); // ILM expired the frame: it never reaches the peer.

    advance(&alice, 3 * DAY_MS);
    to_alice
        .send(&alice, ME, PEER, outgoing("123"))
        .await
        .unwrap();
    relay(&alice, ME, &bob, PEER, &to_bob).await;
    relay(&bob, PEER, &alice, ME, &to_alice).await;
    assert_eq!(
        status_of(&alice, "id-1").await,
        Some(MessageStatus::Delivered)
    );
    assert_eq!(status_of(&alice, "id-0").await, Some(MessageStatus::Sent));

    assert!(!to_alice.redeliver(&alice, ME, PEER).await.unwrap());
    relay(&alice, ME, &bob, PEER, &to_bob).await;
    assert_eq!(
        bob_has(&bob).await,
        vec!["Sup?", "123"],
        "Sup? reached the peer, in order"
    );
    relay(&bob, PEER, &alice, ME, &to_alice).await;
    assert_eq!(
        status_of(&alice, "id-0").await,
        Some(MessageStatus::Delivered)
    );

    advance(&alice, DAY_MS);
    to_alice.redeliver(&alice, ME, PEER).await.unwrap();
    assert!(
        alice.sent.lock().is_empty(),
        "a receipted message is never sent again"
    );
}

#[tokio::test]
async fn a_second_copy_is_receipted_but_stored_once() {
    let (alice, bob) = (FakeAgent::with_window(), FakeAgent::with_window());
    let (to_alice, to_bob) = (Engine::default(), Engine::default());
    to_alice
        .send(&alice, ME, PEER, outgoing("Sup?"))
        .await
        .unwrap();
    let copy = alice.sent.lock()[0].clone();
    alice.sent.lock().push(copy);
    relay(&alice, ME, &bob, PEER, &to_bob).await;
    assert_eq!(bob_has(&bob).await, vec!["Sup?"]);
    assert_eq!(bob.sent.lock().len(), 2, "each copy is receipted");
}

#[tokio::test]
async fn nothing_is_sent_again_while_ilm_holds_it_or_no_link_is_up() {
    let alice = FakeAgent::with_window();
    let engine = Engine::default();
    engine
        .send(&alice, ME, PEER, outgoing("queued"))
        .await
        .unwrap();
    alice.sent.lock().clear();
    advance(&alice, DAY_MS);

    alice.held.lock().insert("id-0".into());
    assert!(
        engine.redeliver(&alice, ME, PEER).await.unwrap(),
        "looked at again later"
    );
    alice.held.lock().clear();
    alice.link_down.store(true, Ordering::SeqCst);
    assert!(!engine.redeliver(&alice, ME, PEER).await.unwrap());
    assert!(alice.sent.lock().is_empty());
}

/// Never silent: a peer that is reachable but never receipts ends in `failed`, with the retry
/// that offers -- and a retry starts its copies over.
#[tokio::test]
async fn a_message_never_receipted_ends_failed_and_a_retry_starts_over() {
    let alice = FakeAgent::with_window();
    let engine = Engine::default();
    engine
        .send(&alice, ME, PEER, outgoing("hello?"))
        .await
        .unwrap();
    for _ in 0..MAX_REDELIVERIES {
        advance(&alice, RECEIPT_GRACE_MS as u64);
        engine.redeliver(&alice, ME, PEER).await.unwrap();
    }
    assert_eq!(alice.sent.lock().len(), 1 + MAX_REDELIVERIES as usize);
    assert_eq!(status_of(&alice, "id-0").await, Some(MessageStatus::Sent));
    advance(&alice, RECEIPT_GRACE_MS as u64);
    engine.redeliver(&alice, ME, PEER).await.unwrap();
    assert_eq!(status_of(&alice, "id-0").await, Some(MessageStatus::Failed));

    engine.resend(&alice, ME, PEER, "id-0").await.unwrap();
    alice.sent.lock().clear();
    advance(&alice, RECEIPT_GRACE_MS as u64);
    engine.redeliver(&alice, ME, PEER).await.unwrap();
    assert_eq!(
        alice.sent.lock().len(),
        1,
        "sent again, not given up at once"
    );
}

/// A message already stuck when this shipped has no index entry: the conversation is indexed
/// from its pages the first time. Control: return an empty list for a missing index and this
/// fails.
#[tokio::test]
async fn a_message_stuck_before_the_index_existed_is_found_and_sent_again() {
    let alice = FakeAgent::with_window();
    let engine = Engine::default();
    engine
        .send(&alice, ME, PEER, outgoing("Sup?"))
        .await
        .unwrap();
    alice.sent.lock().clear();
    alice.kv.0.delete(&outbox_key(ME, PEER)).await.unwrap();
    advance(&alice, DAY_MS);
    engine.redeliver(&alice, ME, PEER).await.unwrap();
    assert_eq!(alice.sent.lock().len(), 1);
}

/// A copy can come days later, behind pages of newer messages: it is still the same message.
/// Control: search only the newest page and the one before (what `already_stored` did) and this
/// fails with the old message stored twice.
#[tokio::test]
async fn a_copy_behind_many_newer_messages_is_still_stored_once() {
    use super::super::command::{self, Envelope};
    use citadel_internal_service_types::MessageType;
    let bob = FakeAgent::with_window();
    let engine = Engine::default();
    let from_alice = |id: String, index: f64| {
        let envelope = Envelope {
            sender_cid: ME,
            recipient_cid: PEER,
            message_id: id,
            index,
            reply_to: None,
            mentions: None,
            attachments: None,
            message_type: MessageType::Text,
            document_id: None,
            document_title: None,
        };
        MessageNotification {
            message: command::messaging_layer(command::message_layer("x", index), &envelope),
            cid: PEER,
            peer_cid: ME,
            request_id: None,
        }
    };
    engine.delivered(&bob, from_alice("old".into(), 1.0)).await;
    for i in 2..160 {
        engine
            .delivered(&bob, from_alice(format!("new-{i}"), i as f64))
            .await;
    }
    engine.delivered(&bob, from_alice("old".into(), 1.0)).await;
    assert_eq!(bob_has(&bob).await.len(), 159);
}
