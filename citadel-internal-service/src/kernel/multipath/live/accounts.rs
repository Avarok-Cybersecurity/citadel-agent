//! What the rest of the agent asks of a session's messenger: open it at sign-in, which publishes
//! this device's mailbox key so the account's peers list the device before anything is sent to
//! it, and the admitted devices of an account, for ILM's roster (kernel/ilm/roster_io.rs).

use super::serve::Command;
use crate::kernel::CitadelWorkspaceService;
use citadel_internal_service_connector::io_interface::IOInterface;
use citadel_sdk::prelude::Ratchet;
use futures::channel::{mpsc, oneshot};

impl<T: IOInterface + Sync, R: Ratchet> CitadelWorkspaceService<T, R> {
    fn session_messenger(&self, cid: u64) -> Result<mpsc::UnboundedSender<Command>, String> {
        let messengers = self
            .messengers
            .clone()
            .ok_or("this agent runs no messenger")?;
        let instance = self
            .server_connection_map
            .read()
            .get(&cid)
            .map(|c| c.instance)
            .ok_or_else(|| format!("{cid} is not signed in"))?;
        Ok(self.messenger_for(&messengers, cid, instance))
    }

    /// Opens session `cid`'s messenger now, publishing this device's mailbox key.
    pub(crate) fn publish_at_sign_in(&self, cid: u64) -> Result<(), String> {
        self.session_messenger(cid).map(drop)
    }

    /// The devices of account `of` that session `cid` would seal to now, verified under `of`'s
    /// pinned identity; this device excluded.
    pub(crate) async fn admitted_devices(
        &self,
        cid: u64,
        of: u64,
    ) -> Result<Vec<[u8; 16]>, String> {
        let commands = self.session_messenger(cid)?;
        let (reply, answer) = oneshot::channel();
        commands
            .unbounded_send(Command::Devices { of, reply })
            .map_err(|_| "the session's messenger stopped".to_string())?;
        answer
            .await
            .map_err(|_| "the session's messenger could not open".to_string())?
    }
}
