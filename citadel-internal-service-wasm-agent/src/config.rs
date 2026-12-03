//! The in-page agent's start-up configuration: the first message the page sends its
//! worker. Every field is required (PCND); the TypeScript mirror is `InPageAgentConfig`
//! in typescript-client/src/transport/agent-transport.ts.

use citadel_internal_service::StunServers;
use citadel_sdk::prelude::{BackendType, CertVerification};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// Exactly the installed agent's `--stun-servers`: three `host:port` entries.
    pub stun_servers: Vec<String>,
    pub backend: AgentBackend,
    pub server_certificate: ServerCertificate,
}

/// Where the SDK keeps accounts. Only memory is ported: the SDK has an OPFS backend, but
/// the agent's own stores beside it (RE-VFS vault, peer key pins) are not (IN-PAGE-AGENT.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentBackend {
    InMemory,
}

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
        Ok(ResolvedConfig {
            stun_servers,
            backend,
            server_certificate,
        })
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
