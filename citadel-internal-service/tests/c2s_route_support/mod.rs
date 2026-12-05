//! One test server reached over either C2S route (R6, A4): its WebSocket, or its WebTransport
//! with the client's WebSocket URL closed, so that a session that works at all crossed the
//! route it was given.

use crate::mailbox_support::{client_backend, path_of, run_client, Session, PASSWORD};
use citadel_internal_service_test_common as common;
use citadel_multipath::{Cid, DeviceId};
use citadel_sdk::prelude::*;
use futures::StreamExt;
use std::future::Future;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug)]
pub enum Route {
    WebSocket,
    WebTransport,
}

/// Test values: a keep-alive well inside the idle timeout, and a head start longer than any
/// test, so a session given the WebTransport route is never one the WebSocket carried.
const TIMINGS: WebTransportTimings = WebTransportTimings {
    keep_alive: Duration::from_secs(1),
    max_idle: Duration::from_secs(10),
};
const HEAD_START: Duration = Duration::from_secs(600);

/// How a client reaches the server over one route.
#[derive(Clone)]
pub struct Dial {
    endpoint: WebSocketEndpoint,
    routes: Option<WebTransportRoutes>,
}

/// A server listening on its WebSocket and on its WebTransport.
pub struct Listening {
    websocket: SocketAddr,
    webtransport: SocketAddr,
}

impl Listening {
    pub fn dial(&self, route: Route) -> Dial {
        match route {
            Route::WebSocket => Dial {
                endpoint: websocket_url(self.websocket.port()),
                routes: None,
            },
            Route::WebTransport => Dial {
                endpoint: websocket_url(closed_tcp_port()),
                routes: Some(routes_to(self.webtransport)),
            },
        }
    }
}

fn websocket_url(port: u16) -> WebSocketEndpoint {
    WebSocketEndpoint::parse(&format!("ws://127.0.0.1:{port}/a4")).expect("a WebSocket URL")
}

/// Every server this test dials is the one WebTransport address; the WebSocket URL it is known
/// by is closed.
fn routes_to(webtransport: SocketAddr) -> WebTransportRoutes {
    WebTransportRoutes::new(
        move |_: &WebSocketEndpoint| {
            WebTransportEndpoint::parse(&format!("https://{webtransport}/a4")).ok()
        },
        HEAD_START,
        TIMINGS,
    )
}

fn closed_tcp_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    listener.local_addr().expect("its address").port()
}

fn free_udp_port() -> u16 {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("a loopback UDP port");
    socket.local_addr().expect("its address").port()
}

/// The server's WebTransport identity: a self-signed certificate for this run only.
fn listen(addr: SocketAddr) -> WebTransportListen {
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).expect("cert");
    WebTransportListen {
        addr,
        certificate_chain_der: vec![cert.cert.der().to_vec()],
        private_key_pkcs8_der: cert.signing_key.serialize_der(),
        timings: TIMINGS,
    }
}

/// Runs `kernel` as a server with a WebSocket and a WebTransport listener beside its TCP one.
pub fn serve<K: NetKernel<StackedRatchet> + 'static>(kernel: K) -> Listening {
    let websocket = TcpListener::bind("127.0.0.1:0").expect("a WebSocket port");
    websocket.set_nonblocking(true).expect("nonblocking");
    let websocket_addr = websocket.local_addr().expect("its address");
    let webtransport = SocketAddr::from(([127, 0, 0, 1], free_udp_port()));
    let (server, _tcp) = common::server_test_node_skip_cert_verification(kernel, |builder| {
        let _ = builder
            .with_bound_websocket_listener(websocket)
            .with_webtransport_listener(listen(webtransport));
    });
    tokio::spawn(server);
    Listening {
        websocket: websocket_addr,
        webtransport,
    }
}

/// A signed-in session's channel, held open until `close` is sent.
pub struct Signed {
    pub device: DeviceId,
    pub channel: PeerChannel<StackedRatchet>,
    pub close: oneshot::Sender<()>,
    pub node: tokio::task::JoinHandle<()>,
}

impl Signed {
    pub fn into_session(self) -> Session {
        Session {
            path: path_of(self.channel),
            device: self.device,
            close: self.close,
            node: self.node,
        }
    }
}

/// Registers `user` (when `register`) and signs in over `dial`, as the agent does: by the
/// server's WebSocket URL, which the client's routes may answer over WebTransport.
pub async fn sign_in_over(dial: &Dial, run: &str, user: &str, register: bool) -> Signed {
    let (hand_tx, hand_rx) = oneshot::channel();
    let (close, closed) = oneshot::channel::<()>();
    let (endpoint, name) = (dial.endpoint.clone(), user.to_string());
    let kernel = RemoteKernel::new(move |remote: NodeRemote<StackedRatchet>| async move {
        if register {
            remote
                .register_to_endpoint(
                    endpoint,
                    name.as_str(),
                    name.as_str(),
                    PASSWORD,
                    default_session_security_settings(),
                    None,
                    common::TEST_SERVER_CERTIFICATE,
                )
                .await?;
        }
        let auth = AuthenticationRequest::credentialed(name, PASSWORD);
        let mut conn = remote
            .connect_with_defaults(auth, common::TEST_SERVER_CERTIFICATE)
            .await?;
        let channel = conn.take_channel().expect("channel");
        let _ = hand_tx.send((conn.cid, conn.device, channel));
        let _ = closed.await;
        conn.disconnect().await?;
        conn.remote.shutdown_kernel().await
    });
    let node = run_client(kernel, client_backend(user, run), dial.routes.clone());
    let (cid, device, channel) = hand_rx.await.expect("signed in");
    Signed {
        device: DeviceId {
            cid: Cid(cid),
            device,
        },
        channel,
        close,
        node,
    }
}

/// A client kernel that hands its remote to `run` once the node is up.
struct RemoteKernel<F> {
    remote: Option<NodeRemote<StackedRatchet>>,
    run: Mutex<Option<F>>,
}

impl<F> RemoteKernel<F> {
    fn new(run: F) -> Self {
        Self {
            remote: None,
            run: Mutex::new(Some(run)),
        }
    }
}

#[async_trait]
impl<F, Fut> NetKernel<StackedRatchet> for RemoteKernel<F>
where
    F: FnOnce(NodeRemote<StackedRatchet>) -> Fut + Send,
    Fut: Future<Output = Result<(), NetworkError>> + Send,
{
    fn load_remote(&mut self, remote: NodeRemote<StackedRatchet>) -> Result<(), NetworkError> {
        self.remote = Some(remote);
        Ok(())
    }
    async fn on_start(&self) -> Result<(), NetworkError> {
        let run = self
            .run
            .lock()
            .unwrap()
            .take()
            .expect("the node starts once");
        run(self.remote.clone().expect("loaded before start")).await
    }
    async fn on_node_event_received(
        &self,
        _: NodeResult<StackedRatchet>,
    ) -> Result<(), NetworkError> {
        Ok(())
    }
    async fn on_stop(&mut self) -> Result<(), NetworkError> {
        Ok(())
    }
}

/// A server that joins the first two sessions to sign in: what one sends, the other receives.
#[derive(Default)]
pub struct PairKernel(Mutex<Option<PeerChannel<StackedRatchet>>>);

#[async_trait]
impl NetKernel<StackedRatchet> for PairKernel {
    fn load_remote(&mut self, _: NodeRemote<StackedRatchet>) -> Result<(), NetworkError> {
        Ok(())
    }
    async fn on_start(&self) -> Result<(), NetworkError> {
        Ok(())
    }
    async fn on_node_event_received(
        &self,
        event: NodeResult<StackedRatchet>,
    ) -> Result<(), NetworkError> {
        let NodeResult::ConnectSuccess(success) = event else {
            return Ok(());
        };
        let first = self.0.lock().unwrap().take();
        let Some(first) = first else {
            *self.0.lock().unwrap() = Some(*success.channel);
            return Ok(());
        };
        let (a_tx, a_rx) = first.split();
        let (b_tx, b_rx) = (*success.channel).split();
        tokio::spawn(relay(a_rx, b_tx));
        tokio::spawn(relay(b_rx, a_tx));
        Ok(())
    }
    async fn on_stop(&mut self) -> Result<(), NetworkError> {
        Ok(())
    }
}

async fn relay(
    mut from: PeerChannelRecvHalf<StackedRatchet>,
    mut to: PeerChannelSendHalf<StackedRatchet>,
) {
    while let Some(frame) = from.next().await {
        if to.send(frame.as_ref().to_vec()).await.is_err() {
            return;
        }
    }
}
