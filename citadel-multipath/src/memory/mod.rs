//! Real, in-memory implementations of every trait: links whose health the
//! caller controls, a server with directory, relay and mailbox, and stores.
//! Single-threaded, like the browser.

mod link;
mod mailbox;
mod server;
mod server_path;
mod store;

pub use link::{pair, LinkControl, MemError, MemLink};
pub use mailbox::MemMailbox;
pub use server::{MemServer, MemServerPath};
pub use store::{MemAccountState, MemClock, MemEnv, MemOutboxStore};
