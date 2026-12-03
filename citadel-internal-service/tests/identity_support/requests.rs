//! The identity requests as the tests send them, and the answers they wait for.

use super::{expect, ChallengeServer, Sink, Stream, UNLOCK};
use citadel_internal_service_test_common as common;
use citadel_internal_service_types::{
    ConnectSuccess, IdentityDiscovery, IdentityOutcome, InternalServiceRequest,
    InternalServiceResponse,
};
use std::error::Error;
use uuid::Uuid;

pub async fn create_identity(
    sink: &mut Sink,
    stream: &mut Stream,
) -> Result<String, Box<dyn Error>> {
    let create = |request_id| InternalServiceRequest::IdentityCreate {
        request_id,
        unlock_password: UNLOCK.as_bytes().to_vec().into(),
    };
    match identity_request(sink, stream, create).await? {
        IdentityOutcome::Created { id_fp, .. } => Ok(id_fp),
        other => Err(format!("{other:?}").into()),
    }
}

/// The identity whose recovery phrase encodes `seed`, imported and left unlocked.
pub async fn import_identity(
    sink: &mut Sink,
    stream: &mut Stream,
    seed: &[u8; 32],
) -> Result<(), Box<dyn Error>> {
    let phrase = citadel_identity::phrase_encode(seed).join(" ");
    let import = |request_id| InternalServiceRequest::IdentityImport {
        request_id,
        phrase: phrase.as_bytes().to_vec().into(),
        unlock_password: UNLOCK.as_bytes().to_vec().into(),
    };
    match identity_request(sink, stream, import).await? {
        IdentityOutcome::Imported { .. } => Ok(()),
        other => Err(format!("{other:?}").into()),
    }
}

pub async fn lock_identity(sink: &mut Sink, stream: &mut Stream) -> Result<(), Box<dyn Error>> {
    let lock = |request_id| InternalServiceRequest::IdentityLock { request_id };
    match identity_request(sink, stream, lock).await? {
        IdentityOutcome::Locked => Ok(()),
        other => Err(format!("{other:?}").into()),
    }
}

pub async fn unlock_identity(sink: &mut Sink, stream: &mut Stream) -> Result<(), Box<dyn Error>> {
    let unlock = |request_id| InternalServiceRequest::IdentityUnlock {
        request_id,
        unlock_password: UNLOCK.as_bytes().to_vec().into(),
    };
    match identity_request(sink, stream, unlock).await? {
        IdentityOutcome::Unlocked { .. } => Ok(()),
        other => Err(format!("{other:?}").into()),
    }
}

/// Sends the identity request `make` builds and waits for its outcome.
async fn identity_request(
    sink: &mut Sink,
    stream: &mut Stream,
    make: impl FnOnce(Uuid) -> InternalServiceRequest,
) -> Result<IdentityOutcome, Box<dyn Error>> {
    let request_id = Uuid::new_v4();
    common::send(sink, make(request_id)).await?;
    expect(stream, |r| match r {
        InternalServiceResponse::IdentitySuccess(s) if s.request_id == Some(request_id) => {
            Some(Ok(s.outcome))
        }
        InternalServiceResponse::IdentityFailure(f) if f.request_id == Some(request_id) => {
            Some(Err(f.message))
        }
        _ => None,
    })
    .await?
    .map_err(Into::into)
}

pub fn register_identity(
    request_id: Uuid,
    server: &ChallengeServer,
    handle: &str,
) -> InternalServiceRequest {
    InternalServiceRequest::RegisterIdentity {
        resume_lifetime_s: None,
        request_id,
        server_addr: server.addr.clone(),
        handle: handle.to_string(),
        full_name: "Identity Test".to_string(),
        discovery: IdentityDiscovery::Pinned {
            server_fp: server.fp(),
        },
        session_security_settings: citadel_sdk::prelude::default_session_security_settings(),
        server_password: None,
        admission_token: None,
    }
}

pub fn connect_identity(request_id: Uuid, cid: u64) -> InternalServiceRequest {
    InternalServiceRequest::ConnectIdentity {
        resume_lifetime_s: None,
        request_id,
        cid,
        session_security_settings: citadel_sdk::prelude::default_session_security_settings(),
        server_password: None,
    }
}

/// The answer to `request_id`'s sign-in: the session's CID, or the failure.
pub async fn signed_in(
    stream: &mut Stream,
    request_id: Uuid,
) -> Result<Result<ConnectSuccess, String>, Box<dyn Error>> {
    expect(stream, |r| match r {
        InternalServiceResponse::ConnectSuccess(s) if s.request_id == Some(request_id) => {
            Some(Ok(s))
        }
        InternalServiceResponse::ConnectFailure(f) if f.request_id == Some(request_id) => {
            Some(Err(format!("{:?}: {}", f.reason_code, f.message)))
        }
        InternalServiceResponse::RegisterFailure(f) if f.request_id == Some(request_id) => {
            Some(Err(format!("{:?}: {}", f.reason_code, f.message)))
        }
        _ => None,
    })
    .await
}

pub async fn disconnect(
    sink: &mut Sink,
    stream: &mut Stream,
    cid: u64,
) -> Result<(), Box<dyn Error>> {
    common::send(
        sink,
        InternalServiceRequest::Disconnect {
            request_id: Uuid::new_v4(),
            cid,
        },
    )
    .await?;
    expect(stream, |r| {
        matches!(r, InternalServiceResponse::DisconnectNotification(_)).then_some(())
    })
    .await
}
