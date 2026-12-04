//! The mailbox store in memory: `MailboxCore` behind a shared cell.

use crate::ids::{Cid, Cursor, DeviceId, Instant};
use crate::path::{Batch, Deposit, DeviceKey};
use crate::server::{Expired, MailboxCore, MailboxStore, Quota, StoreError};
use crate::wire::SealedEnvelope;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

/// Clones share one mailbox.
#[derive(Clone)]
pub struct MemMailbox(pub(crate) Rc<RefCell<MailboxCore>>);

impl MemMailbox {
    pub fn new(quota: Quota) -> Self {
        Self(Rc::new(RefCell::new(MailboxCore::new(quota))))
    }

    pub fn len(&self, dev: DeviceId) -> usize {
        self.0.borrow().len(dev)
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }
}

impl MailboxStore for MemMailbox {
    async fn deposit(
        &self,
        to: DeviceId,
        env: SealedEnvelope,
        expires_at: Instant,
    ) -> Result<Deposit, StoreError> {
        self.0.borrow_mut().deposit(to, env, expires_at)
    }

    async fn take(&self, dev: DeviceId, after: Cursor, max: u32) -> Result<Batch, StoreError> {
        Ok(self.0.borrow().take(dev, after, max))
    }

    async fn ack(&self, dev: DeviceId, up_to: Cursor) -> Result<(), StoreError> {
        self.0.borrow_mut().ack(dev, up_to);
        Ok(())
    }

    async fn expire(&self, now: Instant, until: Instant) -> Result<Vec<Expired>, StoreError> {
        Ok(self.0.borrow_mut().expire(now, until).expired)
    }

    async fn publish(&self, dev: DeviceId, key: DeviceKey) -> Result<(), StoreError> {
        self.0.borrow_mut().publish(dev, key);
        Ok(())
    }

    async fn devices(&self, cid: Cid) -> Result<Vec<(DeviceId, DeviceKey)>, StoreError> {
        Ok(self.0.borrow().devices(cid))
    }
}
