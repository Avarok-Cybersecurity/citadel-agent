//! The mailbox as plain data: every rule a store enforces, with no I/O and no
//! sharing. The in-memory stores wrap it; a SQL store enforces the same rules
//! inside one transaction and is held to them by the same cases.

use super::mailbox::{item_bytes, Expired, Quota, QuotaKind, StoreError};
use crate::ids::{Cid, Cursor, DeviceId, Instant, MessageId, Pointer};
use crate::path::{Batch, Deposit, DeviceKey};
use crate::wire::SealedEnvelope;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

struct Item {
    env: SealedEnvelope,
    expires_at: Instant,
    bytes: u64,
}

struct Box {
    key: DeviceKey,
    /// The last cursor handed out. Never reused, even after an ack empties
    /// the box: a device remembers its acked cursor across restarts.
    last: u64,
    items: BTreeMap<Cursor, Item>,
    by_id: BTreeMap<MessageId, Cursor>,
    bytes: u64,
}

pub struct MailboxCore {
    quota: Quota,
    boxes: BTreeMap<DeviceId, Box>,
    by_expiry: BTreeSet<(Instant, DeviceId, Cursor)>,
    total_items: u64,
    total_bytes: u64,
}

impl MailboxCore {
    pub fn new(quota: Quota) -> Self {
        Self {
            quota,
            boxes: BTreeMap::new(),
            by_expiry: BTreeSet::new(),
            total_items: 0,
            total_bytes: 0,
        }
    }

    pub fn publish(&mut self, dev: DeviceId, key: DeviceKey) {
        match self.boxes.get_mut(&dev) {
            Some(b) => b.key = key,
            None => {
                self.boxes.insert(
                    dev,
                    Box {
                        key,
                        last: 0,
                        items: BTreeMap::new(),
                        by_id: BTreeMap::new(),
                        bytes: 0,
                    },
                );
            }
        }
    }

    pub fn devices(&self, cid: Cid) -> Vec<(DeviceId, DeviceKey)> {
        self.boxes
            .iter()
            .filter(|(d, _)| d.cid == cid)
            .map(|(d, b)| (*d, b.key.clone()))
            .collect()
    }

    pub fn deposit(
        &mut self,
        to: DeviceId,
        env: SealedEnvelope,
        expires_at: Instant,
    ) -> Result<Deposit, StoreError> {
        let quota = self.quota;
        let (total_items, total_bytes) = (self.total_items, self.total_bytes);
        let b = self
            .boxes
            .get_mut(&to)
            .ok_or(StoreError::UnknownDevice(to))?;
        if let Some(cursor) = b.by_id.get(&env.header.id) {
            let at = b.items[cursor].expires_at;
            return Ok(deposit(to, *cursor, at));
        }
        let bytes = item_bytes(&env);
        let over = |which, cap| Err(StoreError::OverQuota { which, cap });
        if b.items.len() as u64 >= quota.device_items {
            return over(QuotaKind::DeviceItems, quota.device_items);
        }
        if b.bytes.saturating_add(bytes) > quota.device_bytes {
            return over(QuotaKind::DeviceBytes, quota.device_bytes);
        }
        if total_items >= quota.total_items {
            return over(QuotaKind::TotalItems, quota.total_items);
        }
        if total_bytes.saturating_add(bytes) > quota.total_bytes {
            return over(QuotaKind::TotalBytes, quota.total_bytes);
        }
        b.last += 1;
        let cursor = Cursor(b.last);
        b.by_id.insert(env.header.id, cursor);
        b.bytes += bytes;
        b.items.insert(
            cursor,
            Item {
                env,
                expires_at,
                bytes,
            },
        );
        self.by_expiry.insert((expires_at, to, cursor));
        self.total_items += 1;
        self.total_bytes += bytes;
        Ok(deposit(to, cursor, expires_at))
    }

    pub fn take(&self, dev: DeviceId, after: Cursor, max: u32) -> Batch {
        let Some(b) = self.boxes.get(&dev) else {
            return Batch::default();
        };
        Batch(
            b.items
                .range(Cursor(after.0.saturating_add(1))..)
                .take(max as usize)
                .map(|(c, item)| (*c, item.env.clone()))
                .collect(),
        )
    }

    /// Removes `dev`'s items through `up_to`; returns their cursors, so a
    /// persistent store deletes exactly what the rule removed.
    pub fn ack(&mut self, dev: DeviceId, up_to: Cursor) -> Vec<Cursor> {
        let gone: Vec<Cursor> = match self.boxes.get(&dev) {
            Some(b) => b.items.range(..=up_to).map(|(c, _)| *c).collect(),
            None => return Vec::new(),
        };
        for cursor in &gone {
            self.remove(dev, *cursor);
        }
        gone
    }

    /// The last cursor handed out to `dev`, for a store that persists it.
    pub fn last(&self, dev: DeviceId) -> Option<Cursor> {
        self.boxes.get(&dev).map(|b| Cursor(b.last))
    }

    /// Rebuilds a device's box as a persistent store saved it: its key and
    /// last cursor, then each item it still holds. A restore is not a
    /// deposit: the items were admitted when they were deposited, so no quota
    /// is checked, and a store whose quota was since lowered holds them until
    /// they are acked or expire.
    pub fn restore(
        &mut self,
        dev: DeviceId,
        key: DeviceKey,
        last: Cursor,
        items: Vec<(Cursor, SealedEnvelope, Instant)>,
    ) {
        self.publish(dev, key);
        let b = self.boxes.get_mut(&dev).expect("published above");
        b.last = b.last.max(last.0);
        for (cursor, env, expires_at) in items {
            let bytes = item_bytes(&env);
            b.last = b.last.max(cursor.0);
            b.by_id.insert(env.header.id, cursor);
            b.bytes += bytes;
            b.items.insert(
                cursor,
                Item {
                    env,
                    expires_at,
                    bytes,
                },
            );
            self.by_expiry.insert((expires_at, dev, cursor));
            self.total_items += 1;
            self.total_bytes += bytes;
        }
    }

    pub fn expire(&mut self, now: Instant) -> Vec<Expired> {
        let due: Vec<(Instant, DeviceId, Cursor)> = self
            .by_expiry
            .iter()
            .take_while(|(at, _, _)| *at <= now)
            .copied()
            .collect();
        due.into_iter()
            .filter_map(|(_, dev, cursor)| self.remove(dev, cursor))
            .map(|env| Expired {
                id: env.header.id,
                from_device: env.header.from_device,
                to_device: env.header.to_device,
            })
            .collect()
    }

    /// Items held for `dev`.
    pub fn len(&self, dev: DeviceId) -> usize {
        self.boxes.get(&dev).map_or(0, |b| b.items.len())
    }

    pub fn is_empty(&self) -> bool {
        self.total_items == 0
    }

    fn remove(&mut self, dev: DeviceId, cursor: Cursor) -> Option<SealedEnvelope> {
        let b = self.boxes.get_mut(&dev)?;
        let item = b.items.remove(&cursor)?;
        b.by_id.remove(&item.env.header.id);
        b.bytes -= item.bytes;
        self.by_expiry.remove(&(item.expires_at, dev, cursor));
        self.total_items -= 1;
        self.total_bytes -= item.bytes;
        Some(item.env)
    }
}

fn deposit(device: DeviceId, cursor: Cursor, expires_at: Instant) -> Deposit {
    Deposit {
        pointer: Pointer { device, cursor },
        expires_at,
    }
}
