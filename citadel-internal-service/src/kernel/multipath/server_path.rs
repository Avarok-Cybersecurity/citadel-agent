//! The C2S channel as a `ServerPath`: each operation is a tagged request the
//! workspace server answers on the same channel (citadel-multipath
//! `server::proto`).
//!
//! One request is in flight at a time (`&mut self`). While it waits, the
//! channel may also bring envelopes other devices relayed here and expiry
//! receipts; those are kept, in order, for `recv` and `take_receipts`.
//!
//! The link must carry only server frames: whoever splits the C2S stream
//! hands this path the frames `is_server_frame` accepts, and the rest to the
//! workspace protocol. A foreign frame here is a wiring fault and is reported.

use citadel_multipath::path::{Batch, Deposit, DeviceKey, DeviceSet, RelayOutcome, ServerPath};
use citadel_multipath::server::{Answer, Conversation, Expired, Op, Refusal, ServerFrame};
use citadel_multipath::wire::SealedEnvelope;
use citadel_multipath::{Cid, Cursor, DeviceId, Frame, FrameLink, LinkError, LinkHealth, Ttl};
use std::collections::VecDeque;

/// What the messenger sends through a `ServerPath` is one account's message
/// fanned out to that account's devices (M4): a direct conversation. Group
/// delivery does not go through the messenger yet.
const MESSENGER_SENDS: Conversation = Conversation::Direct;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum C2sError<E> {
    Link(E),
    /// The server answered, and declined.
    Refused(Refusal),
    /// The server's frame was not what the protocol allows here.
    Protocol(String),
}

impl<E: LinkError> LinkError for C2sError<E> {
    fn is_down(&self) -> bool {
        match self {
            C2sError::Link(e) => e.is_down(),
            C2sError::Refused(_) | C2sError::Protocol(_) => false,
        }
    }
}

pub struct C2sServerPath<L> {
    link: L,
    next_id: u64,
    relayed: VecDeque<Frame>,
    receipts: Vec<Expired>,
}

impl<L> C2sServerPath<L> {
    pub fn new(link: L) -> Self {
        Self {
            link,
            next_id: 0,
            relayed: VecDeque::new(),
            receipts: Vec::new(),
        }
    }

    /// Expiry receipts the server sent this device since the last call.
    pub fn take_receipts(&mut self) -> Vec<Expired> {
        std::mem::take(&mut self.receipts)
    }
}

/// What one frame from the server was.
enum Read {
    Reply(u64, Result<Answer, Refusal>),
    Kept,
}

impl<L: FrameLink> C2sServerPath<L> {
    /// Publish this device's long-term key to the server's directory.
    pub async fn publish(&mut self, key: DeviceKey) -> Result<(), C2sError<L::Error>> {
        match self.call(Op::Publish { key }).await? {
            Answer::Published => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    async fn read(&mut self) -> Result<Read, C2sError<L::Error>> {
        let frame = self.link.recv().await.map_err(C2sError::Link)?;
        match ServerFrame::decode(&frame.0) {
            Ok(ServerFrame::Reply { id, answer }) => Ok(Read::Reply(id, answer)),
            Ok(ServerFrame::Relayed(env)) => {
                self.relayed.push_back(env.to_frame());
                Ok(Read::Kept)
            }
            Ok(ServerFrame::Expired(receipt)) => {
                self.receipts.push(receipt);
                Ok(Read::Kept)
            }
            Ok(ServerFrame::Request { .. }) => {
                Err(C2sError::Protocol("the server sent a request".into()))
            }
            Err(e) => Err(C2sError::Protocol(format!("not a server frame: {e:?}"))),
        }
    }

    async fn call(&mut self, op: Op) -> Result<Answer, C2sError<L::Error>> {
        self.next_id += 1;
        let id = self.next_id;
        let request = ServerFrame::Request { id, op }.encode();
        self.link
            .send(Frame(request))
            .await
            .map_err(C2sError::Link)?;
        loop {
            match self.read().await? {
                Read::Reply(got, answer) if got == id => return answer.map_err(C2sError::Refused),
                // A reply to a call that was abandoned mid-wait: not ours.
                Read::Reply(..) | Read::Kept => continue,
            }
        }
    }
}

fn unexpected<E>(answer: &Answer) -> C2sError<E> {
    C2sError::Protocol(format!("unexpected answer {answer:?}"))
}

impl<L: FrameLink> FrameLink for C2sServerPath<L> {
    type Error = C2sError<L::Error>;

    /// A raw envelope sent to the server is a relay to its recipient.
    async fn send(&mut self, frame: Frame) -> Result<(), Self::Error> {
        let env = SealedEnvelope::from_frame(&frame)
            .map_err(|e| C2sError::Protocol(format!("not an envelope: {e:?}")))?;
        self.relay(env.header.to_device, env).await.map(|_| ())
    }

    /// The next envelope relayed to this device.
    async fn recv(&mut self) -> Result<Frame, Self::Error> {
        loop {
            if let Some(frame) = self.relayed.pop_front() {
                return Ok(frame);
            }
            self.read().await?;
        }
    }

    fn health(&self) -> LinkHealth {
        self.link.health()
    }
}

impl<L: FrameLink> ServerPath for C2sServerPath<L> {
    async fn relay(
        &mut self,
        to: DeviceId,
        env: SealedEnvelope,
    ) -> Result<RelayOutcome, Self::Error> {
        match self
            .call(Op::Relay {
                to,
                env,
                conversation: MESSENGER_SENDS,
            })
            .await?
        {
            Answer::Relayed(outcome) => Ok(outcome),
            other => Err(unexpected(&other)),
        }
    }

    async fn devices(&mut self, cid: Cid) -> Result<DeviceSet, Self::Error> {
        match self.call(Op::Devices { cid }).await? {
            Answer::Devices(set) => Ok(set),
            other => Err(unexpected(&other)),
        }
    }

    async fn deposit(
        &mut self,
        to: DeviceId,
        env: SealedEnvelope,
        ttl: Option<Ttl>,
    ) -> Result<Deposit, Self::Error> {
        match self
            .call(Op::Deposit {
                to,
                env,
                ttl,
                conversation: MESSENGER_SENDS,
            })
            .await?
        {
            Answer::Deposited(deposit) => Ok(deposit),
            other => Err(unexpected(&other)),
        }
    }

    async fn take(&mut self, after: Cursor, max: u32) -> Result<Batch, Self::Error> {
        match self.call(Op::Take { after, max }).await? {
            Answer::Taken(batch) => Ok(batch),
            other => Err(unexpected(&other)),
        }
    }

    async fn ack(&mut self, up_to: Cursor) -> Result<(), Self::Error> {
        match self.call(Op::Ack { up_to }).await? {
            Answer::Acked => Ok(()),
            other => Err(unexpected(&other)),
        }
    }
}
