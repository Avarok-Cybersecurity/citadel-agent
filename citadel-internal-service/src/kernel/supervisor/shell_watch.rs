//! Keeping the network watch open for the shell: one that ended or would not open is opened
//! again when `WatchRestarts` says, and a restart loop is alerted when it says.

use super::policy::SupervisorPolicy;
use super::ports::{NetworkWatch, NetworkWatchSource};
use super::shell::LOG;
use super::types::{Input, Millis};
use super::watch_restarts::{RestartLoop, WatchRestarts};
use citadel_sdk::logging::{error, warn};
use futures::future::BoxFuture;
use futures::FutureExt;
use std::sync::Arc;

pub(super) struct Watch {
    source: Arc<dyn NetworkWatchSource>,
    current: Option<Box<dyn NetworkWatch>>,
    restarts: WatchRestarts,
    reopen_at: Option<Millis>,
}

impl Watch {
    pub fn open(
        source: Arc<dyn NetworkWatchSource>,
        policy: &SupervisorPolicy,
        now: Millis,
    ) -> Self {
        let mut watch = Self {
            source,
            current: None,
            restarts: WatchRestarts::new(policy),
            reopen_at: None,
        };
        watch.try_open(now);
        watch
    }

    /// Whether a watch is open now.
    fn try_open(&mut self, now: Millis) -> bool {
        self.reopen_at = None;
        match self.source.open() {
            Ok(watch) => {
                self.restarts.opened(now);
                self.current = Some(watch);
                true
            }
            Err(err) => {
                warn!(target: LOG, "the network watch could not be opened: {err}");
                self.schedule(now);
                false
            }
        }
    }

    pub fn ended(&mut self, now: Millis) {
        warn!(target: LOG, "the network watch ended; opening it again");
        self.current = None;
        self.schedule(now);
    }

    fn schedule(&mut self, now: Millis) {
        let restart = self.restarts.ended(now);
        if let Some(RestartLoop { restarts, window }) = restart.alert {
            error!(
                target: LOG,
                "the network watch restarted {restarts} times within {} s; address changes may be going unnoticed",
                window.as_secs()
            );
        }
        self.reopen_at = Some(restart.at);
    }

    pub fn reopen_at(&self) -> Option<Millis> {
        self.reopen_at
    }

    /// A change may have come while nothing was watching, so a reopen counts as one.
    pub fn reopen(&mut self, now: Millis) -> Vec<Input> {
        if self.try_open(now) {
            vec![Input::NetworkChanged { now }]
        } else {
            Vec::new()
        }
    }

    pub fn next_change(&mut self) -> BoxFuture<'_, Option<()>> {
        match &mut self.current {
            Some(watch) => watch.next_change(),
            None => futures::future::pending().boxed(),
        }
    }
}
