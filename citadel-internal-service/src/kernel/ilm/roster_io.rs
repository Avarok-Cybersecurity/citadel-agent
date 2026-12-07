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
/// How often every known roster is fetched again: a device added or revoked elsewhere reaches
/// the senders within this, at the latest.
pub(crate) const ROSTER_REFRESH: Duration = Duration::from_secs(10 * 60);

type Known = Arc<RwLock<HashMap<u64, Roster>>>;

pub(crate) struct Rosters {
    cid: u64,
    io: Arc<dyn HostIo>,
    known: Known,
    fetch: UnboundedSender<u64>,
}

impl Rosters {
    /// The account's rosters as stored, and the task that keeps them.
    pub(crate) async fn start(cid: u64, io: Arc<dyn HostIo>) -> Result<Arc<Self>, String> {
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
        let stored = known.clone();
        let known = Arc::new(RwLock::new(known));
        let (fetch, wanted) = unbounded_channel();
        drop(crate::rt::spawn(keep(
            cid,
            io.clone(),
            (known.clone(), stored),
            wanted,
        )));
        Ok(Arc::new(Self {
            cid,
            io,
            known,
            fetch,
        }))
    }
}

impl DeviceDirectory<WrappedMessage> for Rosters {
    fn devices_of(&self, account: &u64) -> Option<BTreeSet<PeerAddress>> {
        // This account's own other devices have no ILM link to reach them by: their copies wait
        // for a transport over the account's mailbox. Unknown, so none is planned.
        if *account == self.cid {
            return None;
        }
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
/// the refresh interval; stores the rosters after a round that changed them, and only then: ILM
/// asks for a listing on every outbound cycle while it has none, and a server that serves none
/// (or an agent with no messenger) would otherwise have every cycle write the store. Ends with
/// the account's ILM.
/// `stored` is what the store holds as the task starts.
async fn keep(
    cid: u64,
    io: Arc<dyn HostIo>,
    (known, mut stored): (Known, HashMap<u64, Roster>),
    mut wanted: UnboundedReceiver<u64>,
) {
    let backend = CitadelWorkspaceBackend::with_channel(cid, AgentChannel::new(io.clone()));
    let mut fetched: HashSet<u64> = HashSet::new();
    let mut refresh = citadel_io::time::interval(ROSTER_REFRESH);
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
        let now = known.read().clone();
        if now == stored {
            continue;
        }
        let bytes = match bincode2::serialize(&now) {
            Ok(bytes) => bytes,
            Err(e) => {
                warn!(target: "citadel", "[ILM-ROSTER] {cid}: the rosters could not be encoded: {e}");
                continue;
            }
        };
        match backend.store_value(ROSTERS_KEY, &bytes).await {
            Ok(()) => stored = now,
            Err(e) => {
                warn!(target: "citadel", "[ILM-ROSTER] {cid}: the rosters could not be stored: {e:?}")
            }
        }
    }
}
