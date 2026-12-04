//! The worker's entry point. The worker script (worker/agent-worker.js) queues whatever the
//! page posts while this module loads, then calls `attach` with that queue; from then on
//! every message arrives here. The first must be `start`; every later one a `frame` to an active
//! agent, or a `handover` request to a standby (citadel-internal-service docs/AGENT-HANDOVER.md).

use crate::config::{AgentConfig, AgentRole};
use crate::envelope::{AgentToPage, PageToAgent};
use crate::port_io::WorkerPortInterface;
use citadel_internal_service::kernel::browser_records::BrowserShelf;
use citadel_internal_service::kernel::handover::{ClaimRefused, Standby};
use citadel_internal_service::kernel::CitadelWorkspaceService;
use citadel_internal_service::{BrowserTransferRoot, AGENT_SUPERVISOR, SERVER_RECONNECT};
use citadel_internal_service_types::{InternalServicePayload, InternalServiceRequest};
use citadel_io::tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use citadel_io::tokio::task::LocalSet;
use citadel_sdk::prelude::{NodeBuilder, StackedRatchet};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use tracing_subscriber::filter::LevelFilter;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent};

/// Never created: the worker has no filesystem, and a request that needs a browser-upload
/// directory fails with `Unsupported` rather than writing anywhere (src/rt.rs).
const NO_FILESYSTEM: &str = "/in-page-agent-has-no-filesystem";

type Inbound = std::io::Result<InternalServicePayload>;

fn scope() -> DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

/// u64 as BigInt and bytes as Uint8Array, as the page's WASM client hands them over.
fn post(message: &AgentToPage) {
    let serializer =
        serde_wasm_bindgen::Serializer::new().serialize_large_number_types_as_bigints(true);
    match serde::Serialize::serialize(message, &serializer) {
        Ok(value) => {
            if let Err(err) = scope().post_message(&value) {
                web_sys::console::error_2(&"[in-page agent] postMessage failed".into(), &err);
            }
        }
        Err(err) => web_sys::console::error_1(&format!("[in-page agent] {err}").into()),
    }
}

fn fatal(reason: String) {
    web_sys::console::error_1(&format!("[in-page agent] fatal: {reason}").into());
    post(&AgentToPage::Fatal { reason });
}

/// What the page's messages feed: before `start`, the receiver waiting for the node.
struct Agent {
    to_kernel: UnboundedSender<Inbound>,
    to_standby: UnboundedSender<InternalServiceRequest>,
    awaiting_start: RefCell<
        Option<(
            UnboundedReceiver<Inbound>,
            UnboundedReceiver<InternalServiceRequest>,
        )>,
    >,
}

impl Agent {
    fn receive(&self, data: JsValue) {
        match serde_wasm_bindgen::from_value::<PageToAgent>(data) {
            Ok(PageToAgent::Start { config }) => match self.awaiting_start.borrow_mut().take() {
                Some((from_page, handovers)) => {
                    wasm_bindgen_futures::spawn_local(run(config, from_page, handovers))
                }
                None => fatal("the agent was started twice".into()),
            },
            Ok(PageToAgent::Frame { data }) => {
                let payload = serde_json::from_str::<InternalServicePayload>(&data)
                    .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err));
                if self.to_kernel.send(payload).is_err() {
                    fatal("the agent's service has stopped".into());
                }
            }
            Ok(PageToAgent::Handover { request }) => {
                if self.to_standby.send(*request).is_err() {
                    fatal(
                        "only a standby answers handover messages; an active agent takes frames"
                            .into(),
                    );
                }
            }
            Err(err) => fatal(format!("a message outside the envelope: {err}")),
        }
    }
}

/// Take over the worker's messages, replaying `early` (posted while the module loaded).
#[wasm_bindgen]
pub fn attach(early: js_sys::Array) {
    std::panic::set_hook(Box::new(|info| fatal(format!("panic: {info}"))));
    crate::console::install(LevelFilter::INFO);

    let (to_kernel, from_page) = unbounded_channel();
    let (to_standby, handovers) = unbounded_channel();
    let agent = Rc::new(Agent {
        to_kernel,
        to_standby,
        awaiting_start: RefCell::new(Some((from_page, handovers))),
    });
    for data in early.iter() {
        agent.receive(data);
    }
    let handler = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        agent.receive(event.data())
    });
    scope().set_onmessage(Some(handler.as_ref().unchecked_ref()));
    // The handler lives as long as the worker.
    handler.forget();
}

/// Inside a LocalSet, as every node runs: the service spawns its tasks (with
/// `citadel_io::spawn`, which is `spawn_local` on wasm) before the node has its own.
async fn run(
    config: AgentConfig,
    from_page: UnboundedReceiver<Inbound>,
    handovers: UnboundedReceiver<InternalServiceRequest>,
) {
    let served = LocalSet::new()
        .run_until(serve(config, from_page, handovers))
        .await;
    let reason = match served {
        Ok(()) => "the agent's node ended".to_string(),
        Err(reason) => reason,
    };
    fatal(reason);
}

async fn serve(
    config: AgentConfig,
    from_page: UnboundedReceiver<Inbound>,
    handovers: UnboundedReceiver<InternalServiceRequest>,
) -> Result<(), String> {
    let config = config.resolve()?;
    if let Some(lock) = config.store.lock_name() {
        if !crate::store_lock::hold(&lock, config.store_lock_wait_ms).await? {
            post(&AgentToPage::StoreHeld { store: lock });
            // Not an error of this agent's: it never started, and must not report a fatal.
            return std::future::pending().await;
        }
    }
    let backend = config.store.backend_type();
    match config.role {
        AgentRole::Standby => return standby(backend, handovers).await,
        AgentRole::Active { lease_ttl_ms } if config.store.keeps_sessions() => {
            drop(handovers);
            let shelf = Arc::new(BrowserShelf::beside(&backend)?);
            let records = Standby::open(backend.clone(), shelf).await?;
            match records.claim_lease(u64::from(lease_ttl_ms)).await {
                Ok(()) => {}
                Err(ClaimRefused::Held(reason)) => {
                    post(&AgentToPage::LeaseHeld { reason });
                    // Not an error of this agent's, as for a held store: it never started.
                    return std::future::pending().await;
                }
                Err(ClaimRefused::Store(why)) => return Err(why),
            }
        }
        AgentRole::Active { .. } => drop(handovers),
    }
    let origin = scope().location().origin();
    let (to_page, mut for_page) = unbounded_channel::<InternalServicePayload>();
    let io = WorkerPortInterface::new(to_page, from_page, origin);
    let service = CitadelWorkspaceService::<_, StackedRatchet>::new(
        io,
        SERVER_RECONNECT,
        BrowserTransferRoot::at(PathBuf::from(NO_FILESYSTEM)),
        config.server_certificate,
    )
    .with_supervisor(AGENT_SUPERVISOR);
    let service = match config.store.keeps_sessions() {
        true => service.with_kept_sessions(Arc::new(BrowserShelf::beside(&backend)?)),
        false => service,
    };

    let mut builder = NodeBuilder::default();
    citadel_internal_service::agent_node::configure(
        &mut builder,
        &service,
        &config.stun_servers,
        backend,
    )
    .await?;
    let node = builder.build(service).map_err(|err| err.to_string())?;

    wasm_bindgen_futures::spawn_local(async move {
        while let Some(payload) = for_page.recv().await {
            match serde_json::to_string(&payload) {
                Ok(data) => post(&AgentToPage::Frame { data }),
                Err(err) => {
                    citadel_sdk::logging::error!(target: "citadel", "[in-page agent] unserialisable response: {err}")
                }
            }
        }
    });

    post(&AgentToPage::Ready);
    node.await.map(|_| ()).map_err(|err| err.to_string())
}

/// The store only: answers handover requests until the page ends the worker.
async fn standby(
    backend: citadel_sdk::prelude::BackendType,
    mut requests: UnboundedReceiver<InternalServiceRequest>,
) -> Result<(), String> {
    let shelf = Arc::new(BrowserShelf::beside(&backend)?);
    let records = Standby::open(backend, shelf).await?;
    post(&AgentToPage::Ready);
    while let Some(request) = requests.recv().await {
        match records.answer(request).await {
            Some(response) => post(&AgentToPage::Handover {
                response: Box::new(response),
            }),
            None => return Err("a standby answers only the handover requests".into()),
        }
    }
    Ok(())
}
