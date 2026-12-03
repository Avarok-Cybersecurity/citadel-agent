//! Which key signs a session's P2P key exchanges, and when the session gets it.
//!
//! Every session signs with its account's key, derived from the agent's identity
//! (`Identity::account_p2p_signer`), whatever it signed in with: `ConnectIdentity`, a typed
//! password, or a registration's connect-after-register all run the one `Connect` handler,
//! which calls [`attach`] once the session is in the map. With the identity locked or absent then,
//! the session starts unsigned; creating, importing or unlocking the identity calls
//! [`attach_all`], which gives every live session that lacks a key its own. Once set, a session
//! keeps its key for its whole life (`Connection::p2p_kex_signer`).
//!
//! A channel whose key exchange already ran unsigned stays unsigned until its next exchange
//! (the next dial or re-key): nothing is redialled to sign it sooner.
//!
//! The account's domain: an identity account's pinned canonical domain, as `ConnectIdentity`
//! derives its password under; any other account's, the canonical domain of the server it
//! registered to (`recovery_domain`), which its recovery phrase and RE-VFS key are bound to
//! already, so every device signing in to the account derives the same key.

use crate::kernel::identity::pin::{self, Pin};
use crate::kernel::CitadelWorkspaceService;
use citadel_identity::{CanonicalDomain, Identity};
use citadel_internal_service_connector::io_interface::IOInterface;
use citadel_sdk::logging::warn;
use citadel_sdk::prelude::{NodeRemote, Ratchet};

/// A pinned account's domain, if `identity` is the one that registered it.
fn of_pin(pin: &Pin, identity: &Identity) -> Result<CanonicalDomain, String> {
    if pin.id_fp != identity.id_fp() {
        return Err(format!(
            "the account belongs to identity {}, not this agent's {}",
            pin.id_fp,
            identity.id_fp()
        ));
    }
    Ok(pin.domain.clone())
}

async fn account_domain<R: Ratchet>(
    remote: &NodeRemote<R>,
    cid: u64,
    identity: &Identity,
) -> Result<CanonicalDomain, String> {
    match pin::load(remote, cid).await? {
        Some(pin) => of_pin(&pin, identity),
        None => crate::kernel::recovery_domain::of_account(remote, cid).await,
    }
}

/// Gives session `cid` its account's key, unless it holds one already or the identity is locked
/// or absent. A session that cannot be given one stays unsigned, and the reason is logged.
pub(crate) async fn attach<T: IOInterface, R: Ratchet>(
    this: &CitadelWorkspaceService<T, R>,
    cid: u64,
) {
    let Some(identity) = this.identity.as_ref().and_then(|h| h.unlocked.current()) else {
        return;
    };
    let username = match this.server_connection_map.read().get(&cid) {
        Some(session) if session.p2p_kex_signer.is_none() => session.username.clone(),
        _ => return,
    };
    let domain = match account_domain(this.remote(), cid, &identity).await {
        Ok(domain) => domain,
        Err(err) => {
            warn!(target: "citadel", "[P2pKex] {cid}: no account key, its exchanges go unsigned: {err}");
            return;
        }
    };
    let signer = identity.account_p2p_signer(&domain, &username);
    if let Some(session) = this.server_connection_map.write().get_mut(&cid) {
        session.p2p_kex_signer.get_or_insert(signer);
    }
}

/// [`attach`] for every live session without a key: the identity was just created, imported or
/// unlocked.
pub(crate) async fn attach_all<T: IOInterface, R: Ratchet>(this: &CitadelWorkspaceService<T, R>) {
    let unsigned: Vec<u64> = this
        .server_connection_map
        .read()
        .iter()
        .filter(|(_, session)| session.p2p_kex_signer.is_none())
        .map(|(cid, _)| *cid)
        .collect();
    for cid in unsigned {
        attach(this, cid).await;
    }
}

#[cfg(test)]
mod tests {
    //! Control: return `Ok(pin.domain.clone())` unconditionally in `of_pin` →
    //! `another_identitys_account_gets_no_key_from_this_one` goes red.
    use super::*;
    use citadel_identity::canonical_domain;

    fn pin_of(identity: &Identity) -> Pin {
        Pin {
            handle: "alice".into(),
            domain: canonical_domain("acme.example").unwrap(),
            server_fp: "x".repeat(16),
            server_pk: None,
            issued_at_s: Some(1),
            id_fp: identity.id_fp(),
        }
    }

    #[test]
    fn a_pinned_account_signs_under_its_pinned_domain() {
        let identity = Identity::from_seed(&[1; 32]);
        let domain = of_pin(&pin_of(&identity), &identity).unwrap();
        assert_eq!(domain.as_str(), "acme.example");
    }

    #[test]
    fn another_identitys_account_gets_no_key_from_this_one() {
        let (mine, theirs) = (Identity::from_seed(&[1; 32]), Identity::from_seed(&[2; 32]));
        let refused = of_pin(&pin_of(&theirs), &mine).unwrap_err();
        assert!(refused.contains(&theirs.id_fp()), "{refused}");
    }
}
