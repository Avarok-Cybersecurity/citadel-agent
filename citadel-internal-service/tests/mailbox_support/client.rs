//! Test clients: each with its own account store, dialling the server directly or through a
//! WebTransport route (R6).

use citadel_sdk::prelude::*;

/// Each user's client keeps its account in a directory of its own, so a
/// later login finds what the registration stored.
pub fn client_backend(user: &str, run: &str) -> BackendType {
    let dir = std::env::temp_dir().join(format!("citadel-r3-{run}-{user}"));
    BackendType::Filesystem(dir.to_string_lossy().into_owned())
}

/// Test value: every test account's password.
pub const PASSWORD: &str = "password-1234";

/// Runs a client node with its own account store in `backend`, until the test ends or the
/// returned task is aborted. `routes` name where servers also answer WebTransport; `None` dials
/// their WebSocket or TCP address alone.
pub fn run_client<K: NetKernel<StackedRatchet> + 'static>(
    kernel: K,
    backend: BackendType,
    routes: Option<WebTransportRoutes>,
) -> tokio::task::JoinHandle<()> {
    let mut builder = DefaultNodeBuilder::default();
    let _ = builder
        .with_link_manager(LinkManagerMode::Legacy)
        .with_stun_servers(citadel_sdk::test_common::LOCALHOST_STUN_SERVERS)
        .with_direct_path(citadel_sdk::prelude::DirectPathPolicy::CONSERVATIVE)
        .with_max_security_level(citadel_sdk::test_common::localhost_max_security_level())
        .with_node_type(NodeType::Peer)
        .with_backend(backend);
    if let Some(routes) = routes {
        // The test server's WebTransport certificate is self-signed, as its WebSocket's is.
        let _ = builder
            .with_insecure_skip_cert_verification()
            .with_webtransport_routes(routes);
    }
    let node = builder.build(kernel).expect("client");
    tokio::spawn(async move {
        if let Err(e) = node.await {
            citadel_sdk::logging::error!(target: "citadel", "client node ended: {e:?}");
        }
    })
}
