//! One session's messenger task: it alone touches the messenger, answering the requests that
//! reach it in order, taking what the server forwards while it waits, and ticking (retries,
//! expiry, owed acks) on the binary's interval. Nothing here is Send: it runs where it started.

use super::session::SessionMessenger;
use super::wire::{committed, failure, kept_through, sent, state, taken};
use citadel_internal_service_types::{InternalServiceResponse, MailboxPosition, MailboxRefusal};
use citadel_multipath::messenger::{Inbound, SendOpts};
use citadel_multipath::{Cid, FrameLink, PathId, Ttl};
use citadel_sdk::prelude::Ratchet;
use futures::channel::{mpsc, oneshot};
use futures::StreamExt;
use std::time::Duration;
use uuid::Uuid;

pub(crate) struct Command {
    pub(crate) request_id: Uuid,
    pub(crate) op: Op,
    pub(crate) reply: oneshot::Sender<InternalServiceResponse>,
}

pub(crate) enum Op {
    Send {
        to: Vec<u64>,
        body: Vec<u8>,
        ttl_ms: Option<u64>,
    },
    Take,
    Commit {
        through: Vec<MailboxPosition>,
    },
    State,
}

enum Event<F> {
    Command(Option<Command>),
    Frame(F),
    Tick,
}

fn absorb(into: &mut Inbound, more: Inbound) {
    into.received.extend(more.received);
    into.delivered.extend(more.delivered);
    into.expired.extend(more.expired);
}

pub(crate) async fn serve<R: Ratchet>(
    cid: u64,
    mut messenger: SessionMessenger<R>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    tick: Duration,
) {
    // What a live path brought since the last take, not yet handed up.
    let mut arrived = Inbound::default();
    let mut ticks = crate::rt::time::interval(tick);
    loop {
        let event = tokio::select! {
            command = commands.next() => Event::Command(command),
            frame = messenger.server_mut().recv() => Event::Frame(frame),
            _ = ticks.tick() => Event::Tick,
        };
        match event {
            Event::Command(None) => return,
            Event::Command(Some(command)) => {
                let response = answer(
                    cid,
                    &mut messenger,
                    &mut arrived,
                    command.request_id,
                    command.op,
                )
                .await;
                let _gone = command.reply.send(response);
            }
            Event::Frame(Ok(frame)) => match messenger.on_frame(PathId::Server, frame).await {
                Ok(inbound) => absorb(&mut arrived, inbound),
                Err(err) => {
                    citadel_sdk::logging::warn!(target: "citadel", "[Mailbox] {cid}: a forwarded frame was refused: {err:?}")
                }
            },
            Event::Frame(Err(err)) => {
                // Its route was replaced or its session ended. The outbox is durable: the next
                // messenger for this account resumes it and sends everything again.
                citadel_sdk::logging::info!(target: "citadel", "[Mailbox] {cid}: the server path ended ({err:?}); the messenger stops");
                return;
            }
            Event::Tick => {
                for event in messenger.tick().await {
                    citadel_sdk::logging::debug!(target: "citadel", "[Mailbox] {cid}: {event:?}");
                }
            }
        }
    }
}

async fn answer<R: Ratchet>(
    cid: u64,
    messenger: &mut SessionMessenger<R>,
    arrived: &mut Inbound,
    request_id: Uuid,
    op: Op,
) -> InternalServiceResponse {
    match op {
        Op::Send { to, body, ttl_ms } => {
            let members: Vec<Cid> = to.into_iter().map(Cid).collect();
            let opts = SendOpts {
                ttl: ttl_ms.map(Ttl),
            };
            sent(
                cid,
                request_id,
                messenger.send_group(&members, &body, opts).await,
            )
        }
        Op::Take => match messenger.fetch_mailbox().await {
            Ok(more) => {
                let mut inbound = std::mem::take(arrived);
                absorb(&mut inbound, more);
                taken(cid, request_id, inbound)
            }
            Err(err) => failure(cid, request_id, MailboxRefusal::Io, format!("{err:?}")),
        },
        Op::Commit { through } => match kept_through(&through) {
            Err(message) => failure(cid, request_id, MailboxRefusal::NotReady, message),
            Ok(kept) => match messenger.commit(&kept).await {
                Ok(()) => committed(cid, request_id),
                Err(err) => failure(cid, request_id, MailboxRefusal::Io, format!("{err:?}")),
            },
        },
        Op::State => state(cid, request_id, messenger.device(), messenger.pending()),
    }
}
