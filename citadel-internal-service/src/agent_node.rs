//! The SDK node every Citadel agent runs, installed (service/src/main.rs) or in-page
//! (citadel-internal-service-wasm-agent): defined once, so the two cannot drift apart.

use crate::kernel::{p2p_kex, revfs_seed, CitadelWorkspaceService};
use crate::stun::StunServers;
use citadel_internal_service_connector::io_interface::IOInterface;
use citadel_sdk::prelude::{
    BackendType, DirectPathPolicy, LinkManagerMode, MaxSecurityLevel, NodeBuilder, NodeType,
    Ratchet, SecurityLevel,
};

/// The owner's production maximum for the agent (2026-11-18); the SDK has no default.
const AGENT_MAX_SECURITY_LEVEL: SecurityLevel = SecurityLevel::Custom(10);

/// Gives `builder` the agent's node: a peer on `backend`, asking `stun_servers`, holding direct
/// P2P routes by `direct_path`, with the service's RE-VFS key source and P2P key-exchange identity
/// kept beside that backend.
pub async fn configure<'a, T: IOInterface + Sync, R: Ratchet>(
    builder: &'a mut NodeBuilder<R>,
    service: &CitadelWorkspaceService<T, R>,
    stun_servers: &StunServers,
    direct_path: DirectPathPolicy,
    backend: BackendType,
) -> Result<&'a mut NodeBuilder<R>, String> {
    let revfs_keys = service.revfs_key_source(revfs_seed::vault_for(&backend)?)?;
    let kex_identity = service
        .p2p_kex_identity(p2p_kex::KexStores::for_backend(&backend)?)
        .await?;
    let max_level =
        MaxSecurityLevel::new(AGENT_MAX_SECURITY_LEVEL).map_err(|err| err.to_string())?;
    Ok(stun_servers
        .apply(builder)
        .with_direct_path(direct_path)
        .with_backend(backend)
        .with_node_type(NodeType::Peer)
        .with_max_security_level(max_level)
        // Managed links are not switched on in this release.
        .with_link_manager(LinkManagerMode::Legacy)
        .with_revfs_key_source(revfs_keys)
        .with_p2p_kex_identity(kex_identity))
}
