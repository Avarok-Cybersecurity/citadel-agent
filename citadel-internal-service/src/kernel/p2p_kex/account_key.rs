//! Reading the account's P2P signing key at Connect.

use citadel_sdk::prelude::{AccountSigningKey, NodeRemote, Ratchet};

/// The account's key, drawn and saved by the SDK if its record predates the key. A record that
/// cannot be read is logged at error level and the session goes unsigned: still encrypted, and
/// shown to its peers as unverified, rather than refused.
pub(crate) async fn account_key<R: Ratchet>(
    remote: &NodeRemote<R>,
    cid: u64,
) -> Option<AccountSigningKey> {
    match remote.account_manager().p2p_signing_key(cid).await {
        Ok(Some(key)) => Some(key),
        Ok(None) => {
            citadel_sdk::logging::error!(target: "citadel", "[Connect] {cid}: no client account record holds a P2P signing key; this session's key exchanges go unsigned");
            None
        }
        Err(err) => {
            citadel_sdk::logging::error!(target: "citadel", "[Connect] {cid}: the P2P signing key could not be read ({err}); this session's key exchanges go unsigned");
            None
        }
    }
}
