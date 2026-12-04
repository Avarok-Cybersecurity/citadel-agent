//! The production ends of the supervisor's ports, and starting a supervisor for an account.

mod clock;
mod dialer;
#[cfg(test)]
mod dialer_tests;
#[cfg(not(target_arch = "wasm32"))]
mod network;
mod paths;
mod reporter;
mod server_link;

use super::ports::{Backlog, NetworkWatchSource};
use super::shell::{Ports, Signal};
use super::types::{Cid, LinkStatus};
use crate::kernel::ilm::{pending_by_peer, HostIo};
use crate::kernel::reconnect::LinkState;
use crate::kernel::CitadelWorkspaceService;
use citadel_internal_service_connector::io_interface::IOInterface;
use citadel_sdk::prelude::Ratchet;
use futures::future::BoxFuture;
use futures::FutureExt;
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
fn network_source() -> Arc<dyn NetworkWatchSource> {
    Arc::new(network::IfWatchSource)
}

/// A worker has no route socket. The browser's `online` event is the in-page agent's
/// equivalent; until the worker host forwards it (docs/IN-PAGE-AGENT.md), every open is
/// refused, and the supervisor runs as it does natively when the OS watch cannot start.
#[cfg(target_arch = "wasm32")]
fn network_source() -> Arc<dyn NetworkWatchSource> {
    struct NoWatchSource;
    impl NetworkWatchSource for NoWatchSource {
        fn open(&self) -> Result<Box<dyn super::ports::NetworkWatch>, String> {
            Err("the in-page agent has no network watch yet".into())
        }
    }
    Arc::new(NoWatchSource)
}

struct IlmBacklog<T, R: Ratchet> {
    this: CitadelWorkspaceService<T, R>,
    cid: u64,
}

impl<T: IOInterface + Sync, R: Ratchet> Backlog for IlmBacklog<T, R> {
    fn pending(&self) -> BoxFuture<'static, Result<HashMap<Cid, u32>, String>> {
        let io: Arc<dyn HostIo> = Arc::new(self.this.clone());
        pending_by_peer(self.cid, io).boxed()
    }
}

impl<T: IOInterface + Sync, R: Ratchet> CitadelWorkspaceService<T, R> {
    /// Start `cid`'s supervisor, beside its ILM, if this service supervises and it has none.
    pub(crate) fn supervise(&self, cid: u64) {
        let Some(policy) = self.supervisor else {
            return;
        };
        let started = self.supervisors.start(
            cid,
            policy,
            Ports {
                clock: Arc::new(clock::TokioClock::new()),
                link: Arc::new(server_link::KernelLink {
                    this: self.clone(),
                    cid,
                    probed: Arc::default(),
                }),
                dialer: Arc::new(dialer::KernelDialer {
                    this: self.clone(),
                    cid,
                }),
                paths: Arc::new(paths::SdkPaths {
                    this: self.clone(),
                    supervisors: self.supervisors.clone(),
                    cid,
                }),
                backlog: Arc::new(IlmBacklog {
                    this: self.clone(),
                    cid,
                }),
                reporter: Arc::new(reporter::WindowReporter {
                    this: self.clone(),
                    cid,
                }),
                network: network_source(),
            },
        );
        if started {
            self.seed_supervisor(cid);
        }
    }

    /// What was already true when the supervisor started: a link that is mid-reconnect.
    fn seed_supervisor(&self, cid: u64) {
        let link = self
            .server_connection_map
            .read()
            .get(&cid)
            .map(|conn| conn.link);
        if matches!(link, Some(LinkState::Reconnecting)) {
            self.supervisors
                .signal(cid, Signal::Link(LinkStatus::Reconnecting));
        }
    }
}
