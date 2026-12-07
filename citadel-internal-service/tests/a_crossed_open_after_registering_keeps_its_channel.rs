//! Two contacts on one supervised agent register to each other and open their chat: both
//! windows declare interest at once, or the second only once the first's dial reached it.
//!
//! Workspace #382 (reconnect-one-c2s): right after such an open, the server ended the pair's
//! routes on an "already connected" refusal of a duplicate accept, both ends shut the channel,
//! and the first message was lost. The open must leave one channel that stays up and carries
//! messages both ways.

use citadel_internal_service_test_common as common;

#[cfg(test)]
mod tests {
    use crate::common::turn_harness::message_one_way;
    use crate::common::{
        register_p2p, server_info_skip_cert_verification, sessions_on_one_supervised_service,
        setup_log, PeerHandle,
    };
    use citadel_internal_service::AGENT_SUPERVISOR;
    use citadel_internal_service_types::{
        ConfigCommand, InternalServiceRequest, InternalServiceResponse,
    };
    use citadel_sdk::prelude::*;
    use std::error::Error;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use uuid::Uuid;

    fn interest(session_cid: u64, peer_cid: u64) -> InternalServiceRequest {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        InternalServiceRequest::ConnectionManagement {
            request_id: Uuid::new_v4(),
            management_command: ConfigCommand::Interest {
                session_cid,
                peer_cid,
                until: now.as_millis() as u64 + 60_000,
            },
        }
    }

    /// What `handle` hears about `peer` within `window`: (connected, disconnected). The window
    /// is long enough for a duplicate accept to be answered and its refusal relayed.
    async fn heard(handle: &mut PeerHandle, peer: u64, window: Duration) -> (u32, u32) {
        let (mut up, mut down) = (0, 0);
        let deadline = tokio::time::Instant::now() + window;
        while let Ok(Some(r)) = tokio::time::timeout_at(deadline, handle.1.recv()).await {
            match r {
                InternalServiceResponse::PeerConnectSuccess(s) if s.peer_cid == peer => up += 1,
                InternalServiceResponse::DisconnectNotification(n) if n.peer_cid == Some(peer) => {
                    down += 1
                }
                _ => {}
            }
        }
        (up, down)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_crossed_open_after_registering_keeps_its_channel() -> Result<(), Box<dyn Error>> {
        setup_log();
        let mut dropped = Vec::new();
        // Round 0: both declare interest at once. Round 1: B declares it once A's dial reached it.
        for round in 0..2 {
            let (server, server_addr) = server_info_skip_cert_verification::<StackedRatchet>();
            tokio::task::spawn(server);
            let tag = format!("crossed-open-{round}");
            let (_, mut sessions) =
                sessions_on_one_supervised_service(&tag, &[server_addr; 2], Some(AGENT_SUPERVISOR))
                    .await?;
            let mut b = sessions.remove(1);
            let mut a = sessions.remove(0);
            let settings = default_session_security_settings();
            register_p2p(
                &mut a.0,
                &mut a.1,
                a.2,
                &mut b.0,
                &mut b.1,
                b.2,
                settings,
                None::<PreSharedKey>,
            )
            .await?;
            a.0.send(interest(a.2, b.2))?;
            if round == 1 {
                while let Some(r) = b.1.recv().await {
                    if matches!(r, InternalServiceResponse::PeerConnectNotification(_)) {
                        break;
                    }
                }
            }
            b.0.send(interest(b.2, a.2))?;
            let (cid_a, cid_b) = (a.2, b.2);
            let (ha, hb) = tokio::join!(
                heard(&mut a, cid_b, Duration::from_secs(3)),
                heard(&mut b, cid_a, Duration::from_secs(3))
            );
            println!("[crossed-open] round {round}: a {ha:?} b {hb:?}");
            if ha.1 + hb.1 > 0 {
                dropped.push(round);
            }
            message_one_way(&a.0, a.2, &mut b.1, b.2).await;
            message_one_way(&b.0, b.2, &mut a.1, a.2).await;
        }
        assert!(
            dropped.is_empty(),
            "the channel dropped after the open in rounds {dropped:?}"
        );
        Ok(())
    }
}
