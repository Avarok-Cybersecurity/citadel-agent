//! A message this account sent from another of its devices: recorded here, in the conversation
//! with the account it was sent to, as the account's own, so every device shows what was sent
//! from any of them. ILM carries the copy over the account's mailbox (kernel/ilm/own_mailbox.rs).
//!
//! Only messages are recorded. Edits, deletions, reactions, receipts and anything of the moment
//! (a ring, typing) concern the device that sent them, and are taken and dropped.

use super::command::{self, Inbound};
use super::engine::{store, Change, Engine};
use super::envelope::received;
use super::io::ConversationIo;
use citadel_internal_service_types::{
    ConversationEventKind, ConversationMessage, MessageNotification, MessageStatus,
};
use citadel_sdk::logging::warn;

impl Engine {
    /// `n.peer_cid` is the account the message was sent to. `false`: not recorded yet.
    pub(crate) async fn own_copy(
        &self,
        io: &dyn ConversationIo,
        cid: u64,
        n: MessageNotification,
    ) -> bool {
        let to = n.peer_cid;
        let Some(Inbound::Message {
            envelope,
            contents,
            timestamp,
        }) = command::read(&n.message)
        else {
            return true;
        };
        if to == cid {
            return true;
        }
        let message = ConversationMessage {
            sender_cid: cid,
            recipient_cid: to,
            status: MessageStatus::Sent,
            ..received(&envelope, contents, timestamp)
        };
        let username = io.peer_username(cid, to);
        let appended = {
            let _held = self.lock(cid, to).await;
            store(io, cid)
                .append(to, &message, username, io.now_ms())
                .await
        };
        match appended {
            Err(e) => {
                warn!(target: "citadel", "[CONVERSATIONS] {cid}: a copy of {} sent from another device was not stored: {e}", message.id);
                false
            }
            Ok(None) => true,
            Ok(Some(metadata)) => {
                let mut change = Change::message(ConversationEventKind::Appended, message);
                change.metadata = Some(metadata);
                self.announce(io, cid, to, change).await;
                true
            }
        }
    }
}
