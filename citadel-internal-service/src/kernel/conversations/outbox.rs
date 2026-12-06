//! Per conversation, the ids of the account's messages that are `sent` and not yet receipted:
//! what redelivery reads, so it never scans a whole conversation.
//!
//! An index of the statuses, not a second record of them: only the status writers
//! (`set_status`, `patch`) keep it, through [`Store::track`]. A conversation stored before the
//! index existed is indexed from its pages the first time it is asked for -- which is also what
//! recovers a message that was already stuck when this shipped.

use super::kv::KvResult;
use super::store::{scoped, Store};
use citadel_internal_service_types::{ConversationMessage, MessageStatus};

/// Whether `message` is one of `own`'s, sent, and waiting for the peer's receipt. A file
/// transfer's message has its own lifecycle and is never sent again as chat.
pub(crate) fn is_unconfirmed(message: &ConversationMessage, own: u64) -> bool {
    message.sender_cid == own
        && message.recipient_cid != own
        && message.status == MessageStatus::Sent
        && message.transfer_id.is_none()
}

pub(crate) fn outbox_key(own: u64, peer: u64) -> String {
    format!("{}_outbox", scoped(own, peer))
}

impl Store<'_> {
    /// The unconfirmed ids for `peer`, indexing the conversation if it never was.
    pub(crate) async fn outbox(&self, peer: u64) -> KvResult<Vec<String>> {
        if let Some(bytes) = self.kv.get(&outbox_key(self.own, peer)).await? {
            return serde_json::from_slice(&bytes).map_err(|e| e.to_string());
        }
        let Some(metadata) = self.load_metadata(peer).await? else {
            return Ok(Vec::new());
        };
        let mut ids = Vec::new();
        for number in 0..=metadata.latest_page {
            if let Some(page) = self.load_page(peer, number).await? {
                ids.extend(
                    page.messages
                        .iter()
                        .filter(|m| is_unconfirmed(m, self.own))
                        .map(|m| m.id.clone()),
                );
            }
        }
        self.save_outbox(peer, &ids).await?;
        Ok(ids)
    }

    pub(crate) async fn save_outbox(&self, peer: u64, ids: &[String]) -> KvResult<()> {
        let bytes = serde_json::to_vec(ids).map_err(|e| e.to_string())?;
        self.kv.set(&outbox_key(self.own, peer), bytes).await
    }

    /// Keep the index in step with a message whose status just changed.
    pub(crate) async fn track(&self, peer: u64, message: &ConversationMessage) -> KvResult<()> {
        if message.sender_cid != self.own {
            return Ok(());
        }
        let mut ids = self.outbox(peer).await?;
        let listed = ids.contains(&message.id);
        match (listed, is_unconfirmed(message, self.own)) {
            (false, true) => ids.push(message.id.clone()),
            (true, false) => ids.retain(|id| *id != message.id),
            _ => return Ok(()),
        }
        self.save_outbox(peer, &ids).await
    }
}
