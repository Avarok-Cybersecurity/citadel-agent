//! Account commits, and acks back to a sender.

use super::send::Outcome;
use super::{Clock, Entropy, Messenger};
use crate::ids::{DeviceId, Seq};
use crate::outbox::OutboxStore;
use crate::path::{PeerPath, ServerPath};
use crate::state::{Account, AccountState, DeviceCrypto, StateError};
use crate::wire::{AckBody, Header, Kind};

#[derive(Debug, PartialEq, Eq)]
pub enum AckError {
    Crypto(crate::state::CryptoError),
}

impl<S, P, A, C, K, O> Messenger<S, P, A, C, K, O>
where
    P: PeerPath,
    A: AccountState,
    C: DeviceCrypto,
    K: Clock + Entropy,
    O: OutboxStore,
{
    /// Apply `change` to the shared account with compare-and-swap, against the
    /// cached version first, reloading only when another device got there
    /// before us.
    pub(super) async fn update_account<T>(
        &mut self,
        mut change: impl FnMut(&mut Account) -> T,
    ) -> Result<T, StateError> {
        for _ in 0..self.limits.commit_attempts {
            let mut next = self.cached.value.clone();
            let out = change(&mut next);
            match self.account.commit(self.cached.version, next.clone()).await {
                Ok(version) => {
                    self.cached = crate::state::Versioned {
                        version,
                        value: next,
                    };
                    return Ok(out);
                }
                Err(StateError::Conflict) => self.cached = self.account.load().await?,
                Err(other) => return Err(other),
            }
        }
        Err(StateError::Conflict)
    }
}

impl<S, P, A, C, K, O> Messenger<S, P, A, C, K, O>
where
    S: ServerPath,
    P: PeerPath,
    A: AccountState,
    C: DeviceCrypto,
    K: Clock + Entropy,
    O: OutboxStore,
{
    /// Tell `to` that everything it sent us up to `up_to` is kept.
    ///
    /// An ack that cannot go out now is not queued: the sender retries the
    /// envelopes it covers, and each duplicate is acked again. That includes
    /// a sender whose key this device has not learned yet: `Held`.
    pub(super) async fn send_ack(&mut self, to: DeviceId, up_to: Seq) -> Result<Outcome, AckError> {
        if self.entry_for(to).is_none() {
            self.refresh_directory(to.cid).await;
        }
        let Some(entry) = self.entry_for(to) else {
            return Ok(Outcome::Held);
        };
        let key = entry.key.clone();
        let header = Header {
            id: self.env.message_id(),
            from_device: self.me,
            to_device: to,
            seq: Seq::NONE,
            kind: Kind::Ack,
            ttl: None,
        };
        let env = self
            .crypto
            .seal_for(&key, header, &AckBody { up_to }.encode())
            .map_err(AckError::Crypto)?;
        Ok(self.put_on_path(to, env, None).await)
    }
}
