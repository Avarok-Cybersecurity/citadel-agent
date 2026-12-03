//! An in-memory server: device directory, presence, relay and mailbox.

use super::link::{carries, Inbox, MemError};
use super::store::MemClock;
use crate::ids::{Cursor, DeviceId, Instant, MessageId, Pointer, Ttl};
use crate::link::{Frame, FrameLink, LinkHealth};
use crate::messenger::Clock;
use crate::path::{Deposit, DeviceKey, ServerPath};
use crate::wire::SealedEnvelope;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::cell::RefCell;

pub(super) struct Device {
    pub(super) key: DeviceKey,
    pub(super) health: LinkHealth,
    pub(super) inbox: Rc<RefCell<Inbox>>,
    pub(super) mailbox: BTreeMap<Cursor, (SealedEnvelope, Instant)>,
    pub(super) by_id: BTreeMap<MessageId, Cursor>,
    pub(super) next_cursor: u64,
}

pub(super) struct State {
    pub(super) max_ttl_ms: u64,
    pub(super) clock: MemClock,
    pub(super) devices: BTreeMap<DeviceId, Device>,
}

/// The server. Clones share it.
#[derive(Clone)]
pub struct MemServer(pub(super) Rc<RefCell<State>>);

/// One device's connection to the server.
pub struct MemServerPath {
    pub(super) server: MemServer,
    pub(super) device: DeviceId,
}

impl MemServer {
    /// `max_ttl_ms` is the configured cap every deposit is clamped to (M2).
    pub fn new(max_ttl_ms: u64, clock: MemClock) -> Self {
        Self(Rc::new(RefCell::new(State {
            max_ttl_ms,
            clock,
            devices: BTreeMap::new(),
        })))
    }

    /// Register a device and connect it. A device already registered keeps
    /// its mailbox: this is a reconnect.
    pub fn register(&self, device: DeviceId, key: DeviceKey) -> MemServerPath {
        let mut state = self.0.borrow_mut();
        if let Some(existing) = state.devices.get_mut(&device) {
            existing.key = key;
            existing.health = LinkHealth::Up { rtt_ms: 1 };
            drop(state);
            return MemServerPath {
                server: self.clone(),
                device,
            };
        }
        state.devices.insert(
            device,
            Device {
                key,
                health: LinkHealth::Up { rtt_ms: 1 },
                inbox: Rc::default(),
                mailbox: BTreeMap::new(),
                by_id: BTreeMap::new(),
                next_cursor: 0,
            },
        );
        drop(state);
        MemServerPath {
            server: self.clone(),
            device,
        }
    }

    /// A device's link to the server changes. Going down loses what was in
    /// flight to it, and makes it offline (M5).
    pub fn set_link(&self, device: DeviceId, health: LinkHealth) {
        let mut state = self.0.borrow_mut();
        let Some(dev) = state.devices.get_mut(&device) else {
            return;
        };
        dev.health = health;
        let mut inbox = dev.inbox.borrow_mut();
        if !carries(health) {
            inbox.queue.clear();
        }
        inbox.wake();
    }

    pub fn link_health(&self, device: DeviceId) -> LinkHealth {
        self.0
            .borrow()
            .devices
            .get(&device)
            .map_or(LinkHealth::Down { since: Instant(0) }, |d| d.health)
    }

    pub fn mailbox_len(&self, device: DeviceId) -> usize {
        self.0
            .borrow()
            .devices
            .get(&device)
            .map_or(0, |d| d.mailbox.len())
    }

    pub(super) fn deposit(
        &self,
        to: DeviceId,
        env: SealedEnvelope,
        ttl: Option<Ttl>,
    ) -> Option<Deposit> {
        let mut state = self.0.borrow_mut();
        let max = state.max_ttl_ms;
        let expires_at = state.clock.now().plus(ttl.map_or(max, |t| t.0.min(max)));
        let dev = state.devices.get_mut(&to)?;
        let cursor = match dev.by_id.get(&env.header.id) {
            Some(existing) => *existing,
            None => {
                dev.next_cursor += 1;
                let cursor = Cursor(dev.next_cursor);
                dev.by_id.insert(env.header.id, cursor);
                dev.mailbox.insert(cursor, (env, expires_at));
                cursor
            }
        };
        let expires_at = dev.mailbox.get(&cursor).map_or(expires_at, |(_, at)| *at);
        Some(Deposit {
            pointer: Pointer { device: to, cursor },
            expires_at,
        })
    }
}

impl MemServerPath {
    pub(super) fn up(&self) -> Result<(), MemError> {
        if carries(self.health()) {
            Ok(())
        } else {
            Err(MemError::Down)
        }
    }

    pub fn try_recv(&mut self) -> Option<Frame> {
        let state = self.server.0.borrow();
        let inbox = state.devices.get(&self.device)?.inbox.clone();
        drop(state);
        let frame = inbox.borrow_mut().queue.pop_front();
        frame
    }
}

impl FrameLink for MemServerPath {
    type Error = MemError;

    /// A raw frame to the server is a relay to whoever it is addressed to.
    async fn send(&mut self, frame: Frame) -> Result<(), MemError> {
        let env = SealedEnvelope::from_frame(&frame).map_err(|_| MemError::Down)?;
        self.relay(env.header.to_device, env).await.map(|_| ())
    }

    async fn recv(&mut self) -> Result<Frame, MemError> {
        let inbox = self
            .server
            .0
            .borrow()
            .devices
            .get(&self.device)
            .map(|d| d.inbox.clone());
        let Some(inbox) = inbox else {
            return Err(MemError::Down);
        };
        let server = self.server.clone();
        let device = self.device;
        Inbox::pop(&inbox, move || {
            server
                .0
                .borrow()
                .devices
                .get(&device)
                .is_some_and(|d| carries(d.health))
        })
        .await
    }

    fn health(&self) -> LinkHealth {
        let state = self.server.0.borrow();
        state
            .devices
            .get(&self.device)
            .map_or(LinkHealth::Down { since: Instant(0) }, |d| d.health)
    }
}
