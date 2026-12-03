//! The in-memory server's side of `ServerPath`: relay, directory, mailbox.

use super::link::{carries, MemError};
use super::server::MemServerPath;
use crate::ids::{Cid, Cursor, DeviceId, Ttl};
use crate::messenger::Clock;
use crate::path::{Batch, Deposit, DeviceEntry, DeviceSet, RelayOutcome, ServerPath};
use crate::plan::Presence;
use crate::wire::SealedEnvelope;

impl ServerPath for MemServerPath {
    async fn relay(&mut self, to: DeviceId, env: SealedEnvelope) -> Result<RelayOutcome, MemError> {
        self.up()?;
        let live = self
            .server
            .0
            .borrow()
            .devices
            .get(&to)
            .filter(|d| carries(d.health))
            .map(|d| d.inbox.clone());
        if let Some(inbox) = live {
            inbox.borrow_mut().push(env.to_frame());
            return Ok(RelayOutcome::Forwarded);
        }
        let ttl = env.header.ttl;
        self.server
            .deposit(to, env, ttl)
            .map(RelayOutcome::Stored)
            .ok_or(MemError::Down)
    }

    async fn devices(&mut self, cid: Cid) -> Result<DeviceSet, MemError> {
        self.up()?;
        let state = self.server.0.borrow();
        let entries = state
            .devices
            .iter()
            .filter(|(d, _)| d.cid == cid)
            .map(|(device, d)| DeviceEntry {
                device: *device,
                key: d.key.clone(),
                presence: if carries(d.health) {
                    Presence::Online
                } else {
                    Presence::Offline
                },
            });
        Ok(DeviceSet(entries.collect()))
    }

    async fn deposit(
        &mut self,
        to: DeviceId,
        env: SealedEnvelope,
        ttl: Option<Ttl>,
    ) -> Result<Deposit, MemError> {
        self.up()?;
        self.server.deposit(to, env, ttl).ok_or(MemError::Down)
    }

    async fn take(&mut self, after: Cursor, max: u32) -> Result<Batch, MemError> {
        self.up()?;
        let state = self.server.0.borrow();
        let now = state.clock.now();
        let Some(dev) = state.devices.get(&self.device) else {
            return Ok(Batch::default());
        };
        let items = dev
            .mailbox
            .range(Cursor(after.0 + 1)..)
            .filter(|(_, (_, at))| *at > now);
        Ok(Batch(
            items
                .take(max as usize)
                .map(|(c, (env, _))| (*c, env.clone()))
                .collect(),
        ))
    }

    async fn ack(&mut self, up_to: Cursor) -> Result<(), MemError> {
        self.up()?;
        let mut state = self.server.0.borrow_mut();
        if let Some(dev) = state.devices.get_mut(&self.device) {
            dev.mailbox.retain(|c, _| *c > up_to);
            dev.by_id.retain(|_, c| *c > up_to);
        }
        Ok(())
    }
}
