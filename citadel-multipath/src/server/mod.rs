//! The server's half of `ServerPath` (part 3): the mailbox, the device
//! directory and relay, as a pure service over a store, the live sessions and
//! a notifier. A workspace server hosts it on each device's C2S channel.

mod core;
pub mod mailbox;
pub mod proto;
pub mod service;

pub use self::core::MailboxCore;
pub use mailbox::{
    expires_at, item_bytes, Expired, MailboxLimits, MailboxStore, Quota, QuotaKind, StoreError,
};
pub use proto::{is_server_frame, Answer, Op, Refusal, ServerFrame, SERVER_FRAME_TAG};
pub use service::{DepositNotifier, NoDepositNotifier, Router, Service};
