//! Which of an account's sent messages to send again: decided from facts, with no I/O.
//!
//! `sent` means only that the account's ILM accepted a message. ILM can let go of it without
//! the peer ever storing it, and none of these tell the conversation:
//! * its queue limit expires a frame the peer never acknowledged (`kernel/ilm/queues.rs`);
//! * a resynchronising peer reports a frontier at or above the frame, and ILM clears the row
//!   unsent;
//! * the frame waits for a device of the peer that no longer links.
//!
//! So a message stayed on one tick for good while later ones were delivered. The peer's
//! `delivered` receipt is the only evidence of delivery: a sent message without one, that ILM
//! no longer holds for the peer's live link, goes again under its own id. The receiver stores an
//! id once and receipts every copy (store.rs), so a copy is never a second message.

use std::collections::{HashMap, HashSet};

/// A receipt younger than this may still be on its way: nothing is sent again before it.
pub(crate) const RECEIPT_GRACE_MS: f64 = 30_000.0;

/// Copies sent to a reachable peer without a receipt before the message is marked failed,
/// with the retry that offers. Counted per agent run.
pub(crate) const MAX_REDELIVERIES: u32 = 5;

/// A message this account sent that the peer has not receipted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unconfirmed {
    pub id: String,
    pub timestamp: f64,
    pub index: f64,
}

/// How often a message has been sent again, and when last.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Tries {
    pub count: u32,
    pub last_ms: f64,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plan {
    /// To send again, oldest first.
    pub resend: Vec<String>,
    /// Sent again `MAX_REDELIVERIES` times without a receipt: to mark failed.
    pub give_up: Vec<String>,
    /// Something was left alone for now (ILM still holds it, or it is too recent): worth
    /// looking at again after `RECEIPT_GRACE_MS`.
    pub deferred: bool,
}

/// What to do with `unconfirmed`, given the ids ILM still holds for the peer's live link.
pub(crate) fn plan(
    mut unconfirmed: Vec<Unconfirmed>,
    held: &HashSet<String>,
    tries: &HashMap<String, Tries>,
    now_ms: f64,
) -> Plan {
    unconfirmed.sort_by(|a, b| {
        a.timestamp
            .total_cmp(&b.timestamp)
            .then(a.index.total_cmp(&b.index))
    });
    let mut plan = Plan::default();
    for message in unconfirmed {
        if held.contains(&message.id) {
            plan.deferred = true;
            continue;
        }
        let tried = tries.get(&message.id).copied().unwrap_or_default();
        let last = if tried.count == 0 {
            message.timestamp
        } else {
            tried.last_ms
        };
        if now_ms - last < RECEIPT_GRACE_MS {
            plan.deferred = true;
        } else if tried.count >= MAX_REDELIVERIES {
            plan.give_up.push(message.id);
        } else {
            plan.resend.push(message.id);
        }
    }
    plan
}

#[cfg(test)]
#[path = "redelivery_tests.rs"]
mod tests;
