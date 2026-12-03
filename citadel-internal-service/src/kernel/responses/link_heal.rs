//! The protocol's heal of a session's link to its server (`NodeResult::LinkHeal`), told to the
//! session's windows as a `SupervisorNotification` about the server link: each failed attempt
//! with its reason and the wait until the next, then how the heal ended.

use crate::kernel::retry_notice::{notice, Retry};
use crate::kernel::CitadelWorkspaceService;
use citadel_internal_service_connector::io_interface::IOInterface;
use citadel_internal_service_types::{
    InternalServiceResponse, RetryReason, RetryTarget, SupervisorNotification, SupervisorState,
};
use citadel_sdk::logging::{info, warn};
use citadel_sdk::prelude::{HealFailure, HealStep, LinkHealEvent, Ratchet};

pub(super) fn handle<T: IOInterface + Sync, R: Ratchet>(
    this: &CitadelWorkspaceService<T, R>,
    event: &LinkHealEvent,
) {
    info!(target: "citadel", "[LinkHeal] {}: attempt {}: {:?}", event.session_cid, event.attempt, event.step);
    match heal_notice(event) {
        Some(notification) => crate::kernel::membership::tell_windows(
            this,
            event.session_cid,
            InternalServiceResponse::SupervisorNotification(notification),
        ),
        None => {
            warn!(target: "citadel", "[LinkHeal] {}: a heal step this agent does not know: {:?}", event.session_cid, event.step)
        }
    }
}

/// What the windows are told of one heal step; `None` for a step newer than this agent.
pub(super) fn heal_notice(event: &LinkHealEvent) -> Option<SupervisorNotification> {
    let (state, reason, next) = match &event.step {
        HealStep::Failed {
            reason,
            next_retry_in,
            ..
        } => (
            SupervisorState::Degraded,
            Some(reason_of(*reason)),
            *next_retry_in,
        ),
        HealStep::Reattached => (SupervisorState::Healed, None, None),
        HealStep::Refused => (
            SupervisorState::SigningInAgain,
            Some(RetryReason::Refused),
            None,
        ),
        HealStep::GaveUp => (SupervisorState::GaveUp, None, None),
        _ => return None,
    };
    let retry = Retry {
        target: RetryTarget::ServerLink,
        attempt: event.attempt,
        reason,
        next,
    };
    Some(notice(event.session_cid, None, state, Some(retry)))
}

fn reason_of(failure: HealFailure) -> RetryReason {
    match failure {
        HealFailure::Unreachable => RetryReason::Unreachable,
        HealFailure::Interrupted => RetryReason::Interrupted,
        HealFailure::TimedOut => RetryReason::TimedOut,
        // `Local`, and any reason newer than this agent: nothing the network did.
        _ => RetryReason::Local,
    }
}

#[cfg(test)]
#[path = "link_heal_tests.rs"]
mod tests;
