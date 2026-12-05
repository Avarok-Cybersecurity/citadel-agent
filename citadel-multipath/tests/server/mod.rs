//! A server under test: the real `Service` over the in-memory store, with the
//! two I/O ports it needs recorded rather than mocked: which devices have a
//! live session (and what was forwarded to them), and what the notifier was
//! told.
#![allow(dead_code)]

use citadel_multipath::memory::{MemClock, MemMailbox};
use citadel_multipath::path::DeviceKey;
use citadel_multipath::server::{
    Conversation, DepositNotifier, MailboxLimits, MailboxStore, Op, Quota, Router, ServerFrame,
    Service,
};
use citadel_multipath::wire::{Header, Kind, SealedEnvelope};
use citadel_multipath::{Cid, Cursor, DeviceId, Instant, MessageId, Seq, Ttl};
use futures::executor::block_on;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub const MAX_TTL_MS: u64 = 1_000;

/// Test values: small enough that each cap is reached in a few deposits.
pub fn limits(quota: Quota) -> MailboxLimits {
    MailboxLimits {
        max_ttl_ms: MAX_TTL_MS,
        max_key_bytes: 64,
        max_take: 4,
        quota,
    }
}

pub const ROOMY: Quota = Quota {
    device_items: 1_000,
    device_bytes: 1 << 20,
    total_items: 10_000,
    total_bytes: 1 << 24,
};

#[derive(Clone, Default)]
pub struct Sessions {
    pub online: Rc<RefCell<BTreeSet<DeviceId>>>,
    pub forwarded: Rc<RefCell<BTreeMap<DeviceId, Vec<ServerFrame>>>>,
}

impl Router for Sessions {
    fn online(&self, device: DeviceId) -> bool {
        self.online.borrow().contains(&device)
    }

    fn forward(&self, device: DeviceId, frame: Vec<u8>) -> bool {
        if !self.online(device) {
            return false;
        }
        let frame = ServerFrame::decode(&frame).expect("a server frame");
        self.forwarded
            .borrow_mut()
            .entry(device)
            .or_default()
            .push(frame);
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    Deposited(DeviceId, Cursor, Instant, Conversation),
    Acked(DeviceId, Cursor),
}

#[derive(Clone, Default)]
pub struct Notifier(pub Rc<RefCell<Vec<Told>>>);

impl DepositNotifier for Notifier {
    async fn deposited(&self, to: DeviceId, up_to: Cursor, at: Instant, c: Conversation) {
        self.0.borrow_mut().push(Told::Deposited(to, up_to, at, c));
    }

    async fn acked(&self, device: DeviceId, up_to: Cursor) {
        self.0.borrow_mut().push(Told::Acked(device, up_to));
    }
}

pub type TestService = Service<MemMailbox, Sessions, Notifier, MemClock>;

pub struct Server {
    pub service: TestService,
    next_id: u64,
}

pub fn dev(cid: u64) -> DeviceId {
    DeviceId {
        cid: Cid(cid),
        device: [0; 16],
    }
}

impl Server {
    pub fn new(quota: Quota) -> Self {
        let service = Service {
            store: MemMailbox::new(quota),
            router: Sessions::default(),
            notifier: Notifier::default(),
            clock: MemClock::default(),
            limits: limits(quota),
        };
        let server = Self {
            service,
            next_id: 0,
        };
        for cid in [1, 2, 3] {
            block_on(
                server
                    .service
                    .store
                    .publish(dev(cid), DeviceKey(vec![cid as u8])),
            )
            .expect("publish");
        }
        server
    }

    pub fn online(&self, device: DeviceId, up: bool) {
        let mut online = self.service.router.online.borrow_mut();
        if up {
            online.insert(device);
        } else {
            online.remove(&device);
        }
    }

    /// Send `op` from `session`'s device and return the server's answer.
    pub fn call(&mut self, session: DeviceId, op: Op) -> ServerFrame {
        self.next_id += 1;
        let frame = ServerFrame::Request {
            id: self.next_id,
            op,
        }
        .encode();
        let reply = block_on(self.service.handle(session, &frame)).expect("a reply");
        let reply = ServerFrame::decode(&reply).expect("decodes");
        match &reply {
            ServerFrame::Reply { id, .. } => assert_eq!(*id, self.next_id, "paired"),
            other => panic!("not a reply: {other:?}"),
        }
        reply
    }

    pub fn told(&self) -> Vec<Told> {
        self.service.notifier.0.borrow().clone()
    }
}

pub fn env(from: DeviceId, to: DeviceId, n: u8, ttl: Option<Ttl>, len: usize) -> SealedEnvelope {
    SealedEnvelope {
        header: Header {
            id: MessageId([n; 16]),
            from_device: from,
            to_device: to,
            seq: Seq(n as u64),
            kind: Kind::Data,
            ttl,
        },
        ct: vec![n; len],
    }
}
