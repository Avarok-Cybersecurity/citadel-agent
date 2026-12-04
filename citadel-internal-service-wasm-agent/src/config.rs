//! The in-page agent's start-up configuration: the first message the page sends its
//! worker. Every field is required (PCND); the TypeScript mirror is `InPageAgentConfig`
//! in typescript-client/src/transport/agent-transport.ts.

use citadel_internal_service::StunServers;
use citadel_sdk::prelude::{BackendType, CertVerification, DirectPathPolicy};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// Exactly the installed agent's `--stun-servers`: three `host:port` entries.
    pub stun_servers: Vec<String>,
    pub backend: AgentBackend,
    pub server_certificate: ServerCertificate,
    pub webrtc: WebRtc,
    pub direct_path: DirectPathConfig,
}

/// When a direct P2P route is trusted with traffic, and when it is demoted to the relay
/// (Citadel-Protocol `peer::direct_probe`): a route carries nothing until a sealed probe has
/// round-tripped over it, and is demoted once its probes or message acks stop coming back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectPathConfig {
    pub probe_interval_ms: u64,
    pub probe_timeout_ms: u64,
    pub ack_timeout_ms: u64,
}

/// Who holds the agent's WebRTC objects for a direct P2P path. A worker has no
/// `RTCPeerConnection`, so either the page that owns it holds them (the start message then
/// carries the MessagePort they are reached by), or nobody does and every peer stays on the
/// server relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebRtc {
    PageHost,
    None,
}

/// Where the SDK keeps accounts. Only memory is ported: the SDK has an OPFS backend, but
/// the agent's own stores beside it (RE-VFS vault, peer key pins) are not (IN-PAGE-AGENT.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentBackend {
    InMemory,
}

/// What the agent demands of a server's certificate. In a browser the browser verifies every
/// `wss://` certificate itself and cannot be told to accept a self-signed one, so
/// `self_signed_accepted` only lets the agent dial plaintext `ws://` (a loopback test server);
/// `required` dials `wss://` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerCertificate {
    Required,
    SelfSignedAccepted,
}

/// A configuration the agent can run with.
#[derive(Debug)]
pub struct ResolvedConfig {
    pub stun_servers: StunServers,
    pub backend: BackendType,
    pub server_certificate: CertVerification,
    pub webrtc: WebRtc,
    pub direct_path: DirectPathPolicy,
}

impl AgentConfig {
    pub fn resolve(self) -> Result<ResolvedConfig, String> {
        let stun_servers = StunServers::parse(&self.stun_servers.join(","))
            .map_err(|why| format!("invalid stun_servers: {why}"))?;
        let backend = match self.backend {
            AgentBackend::InMemory => BackendType::InMemory,
        };
        let server_certificate = match self.server_certificate {
            ServerCertificate::Required => CertVerification::Required,
            ServerCertificate::SelfSignedAccepted => CertVerification::SelfSignedAccepted,
        };
        let DirectPathConfig {
            probe_interval_ms,
            probe_timeout_ms,
            ack_timeout_ms,
        } = self.direct_path;
        let direct_path = DirectPathPolicy::new(
            Duration::from_millis(probe_interval_ms),
            Duration::from_millis(probe_timeout_ms),
            Duration::from_millis(ack_timeout_ms),
        )
        .map_err(|why| format!("invalid direct_path: {why}"))?;
        Ok(ResolvedConfig {
            stun_servers,
            backend,
            server_certificate,
            webrtc: self.webrtc,
            direct_path,
        })
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
