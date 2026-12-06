//! Sending again what the peer never receipted (the decision is redelivery.rs; this carries it
//! out under the conversation's lock).

use super::command::{self, Inbound};
use super::engine::{has_peer, store, to_peer, Change, Engine};
use super::envelope::wire_bytes;
use super::io::ConversationIo;
use super::kv::KvResult;
use super::outbox::is_unconfirmed;
use super::redelivery::{plan, Tries, Unconfirmed, MAX_REDELIVERIES};
use citadel_internal_service_types::{ConversationEventKind, ConversationMessage, MessageStatus};
use citadel_sdk::logging::{info, warn};
use std::collections::HashMap;

/// The conversation message id a queued P2P command carries, if it is a chat message.
pub(crate) fn chat_message_id(bytes: &[u8]) -> Option<String> {
    match command::read(bytes)? {
        Inbound::Message { envelope, .. } => Some(envelope.message_id),
        _ => None,
    }
}

impl Engine {
    /// Send again each of the account's messages to `peer` that has no receipt and that ILM
    /// no longer holds for the peer's live link; mark failed the ones that never got one.
    /// Nothing happens while no link is up. `Ok(true)` means something was left for now and is
    /// worth looking at again after `RECEIPT_GRACE_MS`.
    pub(crate) async fn redeliver(
        &self,
        io: &dyn ConversationIo,
        cid: u64,
        peer: u64,
    ) -> KvResult<bool> {
        if !has_peer(cid, peer) {
            return Ok(false);
        }
        let _held = self.lock(cid, peer).await;
        let s = store(io, cid);
        let ids = s.outbox(peer).await?;
        if ids.is_empty() {
            return Ok(false);
        }
        let Some(held) = io.in_transport(cid, peer).await? else {
            return Ok(false);
        };
        let mut messages: HashMap<String, ConversationMessage> = HashMap::new();
        for id in &ids {
            if let Some((_, page, i)) = s.find(peer, id).await? {
                if is_unconfirmed(&page.messages[i], cid) {
                    messages.insert(id.clone(), page.messages[i].clone());
                }
            }
        }
        if messages.len() != ids.len() {
            // Deleted, or changed by a path that does not keep the index.
            let kept: Vec<String> = ids
                .into_iter()
                .filter(|id| messages.contains_key(id))
                .collect();
            s.save_outbox(peer, &kept).await?;
        }
        let unconfirmed = messages
            .values()
            .map(|m| Unconfirmed {
                id: m.id.clone(),
                timestamp: m.timestamp,
                index: m.index,
            })
            .collect();
        let now = io.now_ms();
        let decided = plan(unconfirmed, &held, &self.tries_of(cid, &messages), now);
        let mut deferred = decided.deferred;
        for id in &decided.resend {
            match to_peer(io, cid, peer, wire_bytes(&messages[id])).await {
                Ok(()) => {
                    let mut tries = self.tries.lock();
                    let entry = tries.entry((cid, id.clone())).or_default();
                    *entry = Tries {
                        count: entry.count + 1,
                        last_ms: now,
                    };
                    info!(target: "citadel", "[CONVERSATIONS] {cid}: {id} to {peer} had no receipt and ILM no longer held it; sent again ({} of {MAX_REDELIVERIES})", entry.count);
                }
                Err(e) => {
                    warn!(target: "citadel", "[CONVERSATIONS] {cid}: could not send {id} to {peer} again: {e}");
                    deferred = true;
                    break;
                }
            }
        }
        for id in &decided.give_up {
            let reason =
                format!("Not confirmed by the recipient after {MAX_REDELIVERIES} attempts");
            if let Some(failed) = s
                .set_status(peer, id, MessageStatus::Failed, Some(reason))
                .await?
            {
                self.announce(
                    io,
                    cid,
                    peer,
                    Change::message(ConversationEventKind::Updated, failed),
                )
                .await;
            }
            self.forget_tries(cid, id);
        }
        Ok(deferred)
    }

    fn tries_of(
        &self,
        cid: u64,
        messages: &HashMap<String, ConversationMessage>,
    ) -> HashMap<String, Tries> {
        let tries = self.tries.lock();
        messages
            .keys()
            .filter_map(|id| tries.get(&(cid, id.clone())).map(|t| (id.clone(), *t)))
            .collect()
    }

    /// A message sent afresh by its sender starts its copies over.
    pub(crate) fn forget_tries(&self, cid: u64, id: &str) {
        let _ = self.tries.lock().remove(&(cid, id.to_string()));
    }
}

#[cfg(test)]
#[path = "redeliver_tests.rs"]
mod tests;
