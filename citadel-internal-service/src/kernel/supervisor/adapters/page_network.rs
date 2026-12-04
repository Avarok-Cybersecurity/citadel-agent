//! The in-page agent's network watch: none yet. A worker has no route socket; the browser's
//! `online` event is its equivalent, and until the page forwards it (docs/IN-PAGE-AGENT.md)
//! the supervisor runs as it does natively without a watch: probing and dialling on its own.

use crate::kernel::supervisor::ports::{NetworkWatch, NetworkWatchSource};
use citadel_sdk::logging::warn;
use futures::future::BoxFuture;
use futures::FutureExt;

/// A watch that never reports a change and never ends, so it is never reopened.
struct NoChanges;

pub(super) struct PageNetworkSource;

impl NetworkWatchSource for PageNetworkSource {
    fn open(&self) -> Result<Box<dyn NetworkWatch>, String> {
        warn!(target: "citadel::supervisor", "the in-page agent has no network watch yet; address changes will not be noticed");
        Ok(Box::new(NoChanges))
    }
}

impl NetworkWatch for NoChanges {
    fn next_change(&mut self) -> BoxFuture<'_, Option<()>> {
        futures::future::pending().boxed()
    }
}
