//! What redelivery reads from the account's ILM, over the real ILM and backend in tests.rs.

use super::*;
use crate::kernel::conversations::command::{self, Envelope};
use crate::kernel::conversations::redeliver::chat_message_id;
use citadel_internal_service_connector::messenger::{PeerAddress, WrappedMessage};
use citadel_internal_service_types::{InternalServicePayload, MessageType};
use intersession_layer_messaging::{Expired, MessageMetadata};

fn chat_bytes(id: &str) -> Vec<u8> {
    let envelope = Envelope {
        sender_cid: ALICE,
        recipient_cid: BOB,
        message_id: id.into(),
        index: 1.0,
        reply_to: None,
        mentions: None,
        attachments: None,
        message_type: MessageType::Text,
        document_id: None,
        document_title: None,
    };
    command::messaging_layer(command::message_layer("Sup?", 5.0), &envelope)
}

/// A frame ILM still queues counts as held only for the device the peer's link reaches: one
/// waiting for a device that no longer links is stranded, and redelivery sends its message
/// again. Control: drop the destination filter in `held_for` and the second assertion fails.
#[tokio::test]
async fn a_queued_chat_frame_is_held_for_its_own_device_only() {
    let (alice, _bob) = pair(); // Bob hosts no ILM: nothing acknowledges, the frame stays queued.
    let a = host(&alice).await;
    send(&a, BOB, &chat_bytes("sup-1")).await;

    let io: Arc<dyn HostIo> = alice.io.clone();
    let held = held_for(
        ALICE,
        io.clone(),
        PeerAddress::first_device(BOB),
        chat_message_id,
    )
    .await
    .unwrap();
    assert_eq!(held, ["sup-1".to_string()].into());
    let other_device = PeerAddress::new(BOB, [7; 16]);
    let stranded = held_for(ALICE, io, other_device, chat_message_id)
        .await
        .unwrap();
    assert!(
        stranded.is_empty(),
        "a frame for another device is not held for this link"
    );
}

/// ILM's queue limit used to be reported to a log line and nothing else. Control: drop the
/// `frames_expired` call in `ReportExpiry` and this fails.
#[tokio::test]
async fn an_expired_frame_is_reported_to_the_account() {
    let (alice, _bob) = pair();
    let queues = super::queues::agent_queues(ALICE, alice.io.clone()).unwrap();
    let message = WrappedMessage::construct_from_parts(
        PeerAddress::first_device(ALICE),
        PeerAddress::first_device(BOB),
        41,
        InternalServicePayload::Request(InternalServiceRequest::Message {
            request_id: Uuid::nil(),
            message: chat_bytes("sup-1"),
            cid: ALICE,
            peer_cid: Some(BOB),
            security_level: SecurityLevel::Standard,
        }),
    );
    queues.on_expired.expired(Expired {
        message,
        queued_at_ms: 0,
    });
    assert_eq!(*alice.io.expired.lock(), vec![(ALICE, BOB)]);
}
