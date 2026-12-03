//! The C2S channel as a `ServerPath`.
//!
//! Its link carries frames today. The server operations it names -- relay,
//! the device directory and the mailbox -- do not exist on the server yet
//! (they arrive with the mailbox phase), so each answers `Unavailable`
//! rather than pretending: the messenger then plans around the server as it
//! would around any refusal, and nothing is lost because the outbox keeps it.

use citadel_multipath::path::{Batch, Deposit, DeviceSet, RelayOutcome, ServerPath};
use citadel_multipath::wire::SealedEnvelope;
use citadel_multipath::{Cid, Cursor, DeviceId, Frame, FrameLink, LinkError, LinkHealth, Ttl};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum C2sError<E> {
    Link(E),
    /// The server does not offer this operation yet.
    Unavailable(&'static str),
}

impl<E: LinkError> LinkError for C2sError<E> {
    fn is_down(&self) -> bool {
        match self {
            C2sError::Link(e) => e.is_down(),
            C2sError::Unavailable(_) => false,
        }
    }
}

pub struct C2sServerPath<L> {
    link: L,
}

impl<L> C2sServerPath<L> {
    pub fn new(link: L) -> Self {
        Self { link }
    }
}

impl<L: FrameLink> FrameLink for C2sServerPath<L> {
    type Error = C2sError<L::Error>;

    async fn send(&mut self, frame: Frame) -> Result<(), Self::Error> {
        self.link.send(frame).await.map_err(C2sError::Link)
    }

    async fn recv(&mut self) -> Result<Frame, Self::Error> {
        self.link.recv().await.map_err(C2sError::Link)
    }

    fn health(&self) -> LinkHealth {
        self.link.health()
    }
}

impl<L: FrameLink> ServerPath for C2sServerPath<L> {
    async fn relay(&mut self, _: DeviceId, _: SealedEnvelope) -> Result<RelayOutcome, Self::Error> {
        Err(C2sError::Unavailable("relay"))
    }

    async fn devices(&mut self, _: Cid) -> Result<DeviceSet, Self::Error> {
        Err(C2sError::Unavailable("devices"))
    }

    async fn deposit(
        &mut self,
        _: DeviceId,
        _: SealedEnvelope,
        _: Option<Ttl>,
    ) -> Result<Deposit, Self::Error> {
        Err(C2sError::Unavailable("deposit"))
    }

    async fn take(&mut self, _: Cursor, _: u32) -> Result<Batch, Self::Error> {
        Err(C2sError::Unavailable("take"))
    }

    async fn ack(&mut self, _: Cursor) -> Result<(), Self::Error> {
        Err(C2sError::Unavailable("ack"))
    }
}
