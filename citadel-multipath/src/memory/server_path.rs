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
            .map_err(MemError::Refused)
    }

    async fn devices(&mut self, cid: Cid) -> Result<DeviceSet, MemError> {
        self.up()?;
        let state = self.server.0.borrow();
        let found = state.mailbox.0.borrow().devices(cid);
        let entries = found.into_iter().map(|(device, key)| DeviceEntry {
            device,
            key,
            presence: match state.devices.get(&device) {
                Some(d) if carries(d.health) => Presence::Online,
                _ => Presence::Offline,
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
        self.server.deposit(to, env, ttl).map_err(MemError::Refused)
    }

    async fn take(&mut self, after: Cursor, max: u32) -> Result<Batch, MemError> {
        self.up()?;
        let state = self.server.0.borrow();
        let mut core = state.mailbox.0.borrow_mut();
        let now = state.clock.now();
        core.expire(now, now.plus(state.limits.max_ttl_ms));
        Ok(core.take(self.device, after, max))
    }

    async fn ack(&mut self, up_to: Cursor) -> Result<(), MemError> {
        self.up()?;
        let state = self.server.0.borrow();
        state.mailbox.0.borrow_mut().ack(self.device, up_to);
        Ok(())
    }
}
