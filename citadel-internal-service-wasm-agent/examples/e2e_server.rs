//! The server the in-page agent's E2E signs in to (e2e/run.mjs): the agent's own test server
//! (post-quantum sign-in, which issues the recovery phrase the agent requires of a
//! registration), with a WebSocket listener, the only transport a browser has.
//!
//! Usage: cargo run -p citadel-internal-service-wasm-agent --example e2e_server -- <tcp> <ws>

use citadel_internal_service_test_common::server_test_node_on_listener;
use citadel_sdk::prefabs::server::empty::EmptyKernel;
use citadel_sdk::prelude::*;
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    citadel_sdk::logging::setup_log();
    let mut args = std::env::args().skip(1);
    let (Some(tcp), Some(ws)) = (args.next(), args.next()) else {
        return Err("usage: e2e_server <tcp addr> <ws addr>".into());
    };
    let ws: SocketAddr = ws.parse()?;
    let listener = std::net::TcpListener::bind(tcp.parse::<SocketAddr>()?)?;
    let (node, tcp) = server_test_node_on_listener(
        EmptyKernel::<StackedRatchet>::default(),
        listener,
        |builder| {
            let _ = builder
                .with_websocket_listener(ws)
                // A post-quantum server never runs Argon2; zero lanes would fail if it did.
                .with_server_argon_settings(ArgonDefaultServerSettings {
                    lanes: 0,
                    ..Default::default()
                });
        },
    );
    println!("e2e server: tcp {tcp}, ws {ws}");
    node.await?;
    Ok(())
}
