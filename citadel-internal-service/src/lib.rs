pub mod data_format;
pub mod kernel;
#[cfg(test)]
mod link_mode_guard_tests;
pub mod path_policy;
pub mod stun;
pub mod telemetry;
pub mod updater;

pub use stun::StunServers;
pub use updater::UpdaterConfig;

pub use kernel::reconnect::policy::{ReconnectPolicy, SERVER_RECONNECT};
pub use kernel::reconnect::LOG_TARGET as RECONNECT_LOG_TARGET;
pub use kernel::supervisor::{Backoff, SupervisorPolicy, AGENT_SUPERVISOR};

// Re-export the browser-transfer startup sweep so the binary entrypoint
// can call it before the runtime spins up, without exposing the full
// internal `requests::file` module.
pub use kernel::apps::{
    AppNetConfig, AppSessionConfig, AuthoritySignal, HostNetAuthority, KernelGrant, PinEntry,
    PinError, PinnedServer, SessionLimits,
};
pub use kernel::requests::file::upload::sweep_stale_browser_transfers;
pub use kernel::{BrowserTransferRoot, OsLauncher, SystemLauncher};

/// Re-exported so the binaries that build a WebSocket service can name the
/// policy without depending on the connector crate directly.
#[cfg(feature = "websockets")]
pub use citadel_internal_service_connector::io_interface::origin_policy::OriginPolicy;
