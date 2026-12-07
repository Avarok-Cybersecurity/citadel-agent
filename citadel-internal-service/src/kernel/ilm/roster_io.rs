//! The account's rosters of its peers' devices, and its own: what ILM sends every message to
//! (roster.rs). `devices_of` answers from memory, as ILM asks on every outbound cycle; a task
//! of its own fetches admitted listings and keeps the rosters in the account's store.

use super::channel::AgentChannel;
use super::roster::Roster;
use super::HostIo;
use citadel_internal_service_connector::messenger::backend::CitadelWorkspaceBackend;
use citadel_internal_service_connector::messenger::{PeerAddress, WrappedMessage};
use citadel_sdk::logging::{debug, warn};
use intersession_layer_messaging::{Backend, DeviceDirectory};
use parking_lot::RwLock;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const ROSTERS_KEY: &str = "ilm_rosters";

type Known = Arc<RwLock<HashMap<u64, Roster>>>;

pub(crate) struct Rosters {
    cid: u64,
    io: Arc<dyn HostIo>,
    known: Known,
    fetch: UnboundedSender<u64>,
}

impl Rosters {
    /// The account's rosters as stored, and the task that keeps them.
    /// Every known roster is fetched again each `refresh` (registry.rs `Pacing`).
    pub(crate) async fn start(
        cid: u64,
        io: Arc<dyn HostIo>,
        refresh: Duration,
    ) -> Result<Arc<Self>, String> {
        let backend = CitadelWorkspaceBackend::with_channel(cid, AgentChannel::new(io.clone()));
        let stored = backend
            .load_value(ROSTERS_KEY)
            .await
            .map_err(|e| format!("the device rosters: {e:?}"))?;
        let known: HashMap<u64, Roster> = match stored {
            Some(bytes) => {
                bincode2::deserialize(&bytes).map_err(|e| format!("the device rosters: {e}"))?
            }
            None => HashMap::new(),
        };
        let known = Arc::new(RwLock::new(known));
        let (fetch, wanted) = unbounded_channel();
        drop(crate::rt::spawn(keep(
            cid,
            io.clone(),
            known.clone(),
            wanted,
            refresh,
        )));
        Ok(Arc::new(Self {
            cid,
            io,
            known,
            fetch,
        }))
    }
}

impl Rosters {
    /// This account's other devices, as far as known: what its mailbox reaches.
    pub(crate) fn own_devices(&self) -> Vec<PeerAddress> {
        self.devices_of(&self.cid)
            .map(|set| set.into_iter().collect())
            .unwrap_or_default()
    }
}

impl DeviceDirectory<WrappedMessage> for Rosters {
    fn devices_of(&self, account: &u64) -> Option<BTreeSet<PeerAddress>> {
        let linked: Vec<_> = self
            .io
            .connected_peers(self.cid)
            .into_iter()
            .filter_map(|(cid, device)| (cid == *account).then_some(device))
            .collect();
        let revoked = self.io.revoked_devices(self.cid, *account);
        let mut known = self.known.write();
        let roster = known.entry(*account).or_default();
        let mut fetch = roster.listed.is_none();
        for device in linked {
            fetch |= roster.linked(device);
        }
        roster.revoked.extend(revoked);
        let devices = roster.devices();
        drop(known);
        if fetch {
            let _ = self.fetch.send(*account);
        }
        devices.map(|set| {
            set.into_iter()
                .map(|d| PeerAddress::new(*account, d))
                .collect()
        })
    }
}

/// Fetches the accounts asked for, each at most once between refreshes, and every known one on
/// the refresh interval; stores the rosters after each round. Ends with the account's ILM.
async fn keep(
    cid: u64,
    io: Arc<dyn HostIo>,
    known: Known,
    mut wanted: UnboundedReceiver<u64>,
    refresh: Duration,
) {
    let backend = CitadelWorkspaceBackend::with_channel(cid, AgentChannel::new(io.clone()));
    let mut fetched: HashSet<u64> = HashSet::new();
    let mut refresh = citadel_io::time::interval(refresh);
    loop {
        let accounts: Vec<u64> = tokio::select! {
            asked = wanted.recv() => match asked {
                Some(account) => vec![account],
                None => return,
            },
            _ = refresh.tick() => {
                fetched.clear();
                known.read().keys().copied().collect()
            }
        };
        for account in accounts {
            if !fetched.insert(account) {
                continue;
            }
            match io.admitted_devices(cid, account).await {
                Ok(devices) => {
                    let revoked = io.revoked_devices(cid, account);
                    known
                        .write()
                        .entry(account)
                        .or_default()
                        .listed(devices.into_iter().collect(), revoked.into_iter().collect());
                }
                Err(e) => {
                    debug!(target: "citadel", "[ILM-ROSTER] {cid}: no listing for {account} yet: {e}")
                }
            }
        }
        let bytes = match bincode2::serialize(&*known.read()) {
            Ok(bytes) => bytes,
            Err(e) => {
                warn!(target: "citadel", "[ILM-ROSTER] {cid}: the rosters could not be encoded: {e}");
                continue;
            }
        };
        if let Err(e) = backend.store_value(ROSTERS_KEY, &bytes).await {
            warn!(target: "citadel", "[ILM-ROSTER] {cid}: the rosters could not be stored: {e:?}");
        }
    }
}
