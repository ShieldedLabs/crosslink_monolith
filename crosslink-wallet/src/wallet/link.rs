//! The wallet's STP client to a Crosslink node's wallet endpoint (the `crosslink-visualizer-link`
//! protocol): discovery of the node's gRPC endpoint, the visualizer feed, and control calls.
//!
//! Chain data does not travel here; it stays on lightwalletd gRPC. STP carries unordered,
//! best-effort messages, so every request has an id and a request that got no answer is sent
//! again until it is answered or times out. The node answers a repeated id from its cache, so
//! a resent control call runs once.
//!
//! The visualizer feed is pushed (`crosslink_visualizer_link::delta`): while viz is on, the
//! client subscribes with the GUI's newest request and the node sends updates of what changed.
//! A [VizMirror] applies them in order and acknowledges each; the GUI gets each as a
//! [ResponseFromZebra] to merge. The subscription is resent when the request changes, and every
//! [KEEPALIVE_EVERY] with the client's position, which also covers a lost subscription or
//! acknowledgement. Turning viz off unsubscribes.
//!
//! STP has no close message, so [NodeLink::disconnect] tells the node with
//! [ClientMsg::Disconnect] before the process goes.
//!
//! Everything runs on two plain threads (the STP pump and this client's own loop), so the
//! blocking [NodeLink::request] works from any thread; async code wraps it in
//! `spawn_blocking`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crosslink_visualizer_link::{
    ClientMsg, ControlCmd, ControlResult, Discovery, FromNode, NodeMsg, RequestToZebra, ResponseFromZebra,
    ToNode, VizMirror, MAX_MESSAGE_SIZE, PROTOCOL_VERSION, STP_APP_PROTOCOL,
};
use shielded_transport_pigeon::pump::{Event, LockfreeEndpoint};
use shielded_transport_pigeon::stp::{
    new_keypair_from_connect_magic1_with_seed, new_pump_with_options, ConnectionKey, Dscp,
    IdentityKeyPair, NetworkThreadOptions, STPAddress, CONNECT_MAGIC1_PQ3,
};

/// How often an unanswered request is sent again.
const RESEND_EVERY: Duration = Duration::from_millis(700);
/// How long to wait before dialling again after a failed or lost connection.
const REDIAL_EVERY: Duration = Duration::from_secs(2);
/// A connection on which nothing at all arrives for this long is assumed dead and redialled.
/// The client's own Hello, resent while idle, keeps a healthy connection busy.
const KEEPALIVE_EVERY: Duration = Duration::from_secs(5);
/// A subscription that brought no update for this long is sent again.
const VIZ_RESUBSCRIBE: Duration = Duration::from_millis(1500);
/// How long [NodeLink::disconnect] lets the pump carry the goodbye before stopping it.
const GOODBYE_GRACE: Duration = Duration::from_millis(150);

/// The x25519 identity the wallet presents to nodes, derived from the wallet's seed so it is
/// the same on every run. A node operator allowlists its public key ([NodeLink::client_key])
/// for control calls. The seed cannot be recovered from it.
pub fn client_identity(wallet_seed: &[u8; 32]) -> IdentityKeyPair {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"crosslink-wallet stp client identity v1");
    hash.update(wallet_seed);
    let derived: [u8; 32] = hash.finalize().into();
    new_keypair_from_connect_magic1_with_seed(CONNECT_MAGIC1_PQ3, derived)
        .expect("pqIK3 is a supported magic1")
}

/// The printable form of an identity's public key: base64, the last field of an STP address,
/// as a node's `crosslink.stp_control_keys` takes it.
pub fn client_key_string(identity: &IdentityKeyPair) -> String {
    shielded_transport_pigeon::stp::b64(&identity.public)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkStatus {
    Connecting,
    Connected,
    /// The last dial or connection failed; the link redials on its own.
    Down(String),
}

struct Pending {
    bytes: Vec<u8>,
    sent_at: Option<Instant>,
    deadline: Instant,
    reply: mpsc::Sender<Result<NodeMsg, String>>,
}

enum Cmd {
    Request { msg: ClientMsg, timeout: Duration, reply: mpsc::Sender<Result<NodeMsg, String>> },
    Viz(RequestToZebra),
    /// Say goodbye to the node and stop; answered once done.
    Disconnect(mpsc::Sender<()>),
}

struct Shared {
    status: Mutex<LinkStatus>,
    discovery: Mutex<Option<Discovery>>,
    viz_enabled: AtomicBool,
    viz_out: Mutex<Option<mpsc::SyncSender<ResponseFromZebra>>>,
    stop: AtomicBool,
}

/// A handle to the client; clones share one connection. Dropping the last handle stops it.
#[derive(Clone)]
pub struct NodeLink {
    cmds: mpsc::Sender<Cmd>,
    shared: Arc<Shared>,
    address: STPAddress,
    client_key: String,
    _owner: Arc<Stopper>,
}

struct Stopper(Arc<Shared>);
impl Drop for Stopper {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::SeqCst);
    }
}

impl NodeLink {
    /// Starts dialling `address` with `identity` and keeps the connection up.
    pub fn start(address: STPAddress, identity: IdentityKeyPair) -> NodeLink {
        let client_key = client_key_string(&identity);
        let shared = Arc::new(Shared {
            status: Mutex::new(LinkStatus::Connecting),
            discovery: Mutex::new(None),
            viz_enabled: AtomicBool::new(false),
            viz_out: Mutex::new(None),
            stop: AtomicBool::new(false),
        });
        let (cmds, cmd_rx) = mpsc::channel();
        let options = NetworkThreadOptions {
            application_protocols: vec![STP_APP_PROTOCOL],
            send_queue_count: 1,
            ..Default::default()
        };
        // Port 0: the OS picks one; nobody dials a wallet. The send buffer's upper bound must
        // exceed the largest message (a viz response or a test-format file).
        let (mut pump, endpoint) =
            new_pump_with_options(0, None, (1_000_000, 512 * 1024, 4 * MAX_MESSAGE_SIZE as u32), MAX_MESSAGE_SIZE, options);
        let pump_stop = shared.clone();
        std::thread::Builder::new()
            .name("wallet-stp-pump".into())
            .spawn(move || {
                while !pump_stop.stop.load(Ordering::Acquire) {
                    pump.run_for(Duration::from_millis(50));
                }
            })
            .expect("failed to spawn the STP pump thread");
        let loop_shared = shared.clone();
        let loop_address = address.clone();
        std::thread::Builder::new()
            .name("wallet-stp-link".into())
            .spawn(move || ClientLoop::new(identity, endpoint, loop_address, loop_shared, cmd_rx).run())
            .expect("failed to spawn the STP link thread");
        NodeLink { cmds, _owner: Arc::new(Stopper(shared.clone())), shared, address, client_key }
    }

    pub fn address(&self) -> &STPAddress { &self.address }
    /// This wallet's public key on the link, for the node operator's control allowlist.
    pub fn client_key(&self) -> &str { &self.client_key }
    pub fn status(&self) -> LinkStatus { self.shared.status.lock().unwrap().clone() }
    pub fn is_connected(&self) -> bool { self.status() == LinkStatus::Connected }

    /// Sends `msg` and blocks for the node's answer, resending while unanswered.
    pub fn request(&self, msg: ClientMsg, timeout: Duration) -> Result<NodeMsg, String> {
        let (reply, rx) = mpsc::channel();
        self.cmds.send(Cmd::Request { msg, timeout, reply }).map_err(|_| "the node link has stopped".to_string())?;
        rx.recv().unwrap_or_else(|_| Err("the node link has stopped".to_string()))
    }

    /// The node's gRPC endpoint description. Cached after the first answer.
    pub fn discover(&self, timeout: Duration) -> Result<Discovery, String> {
        if let Some(d) = self.shared.discovery.lock().unwrap().clone() {
            return Ok(d);
        }
        match self.request(ClientMsg::Discover, timeout)? {
            NodeMsg::Discovery(d) => {
                *self.shared.discovery.lock().unwrap() = Some(d.clone());
                Ok(d)
            }
            NodeMsg::Error(e) => Err(format!("node refused discovery: {e}")),
            other => Err(format!("unexpected answer to discovery: {}", msg_kind(&other))),
        }
    }

    /// Runs a control command on the node. Fails with a message naming this wallet's key
    /// when the node has not allowlisted it.
    pub fn control(&self, cmd: ControlCmd, timeout: Duration) -> Result<ControlResult, String> {
        match self.request(ClientMsg::Control(cmd), timeout)? {
            NodeMsg::ControlResult(ControlResult::Unauthorized) => Err(format!(
                "the node does not allow this wallet's control calls; ask its operator to allowlist wallet key {}",
                self.client_key
            )),
            NodeMsg::ControlResult(ControlResult::Failed(e)) => Err(format!("the node could not do it: {e}")),
            NodeMsg::ControlResult(r) => Ok(r),
            NodeMsg::Error(e) => Err(format!("node error: {e}")),
            other => Err(format!("unexpected answer to a control call: {}", msg_kind(&other))),
        }
    }

    /// Where the node's viz answers go (while viz is enabled). Replaces an earlier sink.
    pub fn set_viz_sink(&self, responses: mpsc::SyncSender<ResponseFromZebra>) {
        *self.shared.viz_out.lock().unwrap() = Some(responses);
    }

    /// Sets what the visualizer subscription asks for; the GUI sends it every frame, and only a
    /// change goes to the node. Dropped while viz is off, so nothing leaves the wallet then.
    pub fn send_viz(&self, request: RequestToZebra) {
        if self.shared.viz_enabled.load(Ordering::Relaxed) {
            let _ = self.cmds.send(Cmd::Viz(request));
        }
    }

    /// Tells the node this wallet is leaving, so it frees the connection at once instead of
    /// waiting for it to time out, and stops the link. Blocks briefly; for quitting.
    pub fn disconnect(&self) {
        let (done, rx) = mpsc::channel();
        if self.cmds.send(Cmd::Disconnect(done)).is_ok() {
            let _ = rx.recv_timeout(GOODBYE_GRACE * 4);
        }
    }

    pub fn set_viz_enabled(&self, on: bool) { self.shared.viz_enabled.store(on, Ordering::Relaxed); }
    pub fn viz_enabled(&self) -> bool { self.shared.viz_enabled.load(Ordering::Relaxed) }
}

fn msg_kind(msg: &NodeMsg) -> &'static str {
    match msg {
        NodeMsg::Hello { .. } => "Hello",
        NodeMsg::Discovery(_) => "Discovery",
        NodeMsg::VizUpdate(_) => "VizUpdate",
        NodeMsg::ControlResult(_) => "ControlResult",
        NodeMsg::Error(_) => "Error",
    }
}

struct ClientLoop {
    identity: IdentityKeyPair,
    endpoint: LockfreeEndpoint,
    address: STPAddress,
    shared: Arc<Shared>,
    cmds: mpsc::Receiver<Cmd>,
    peer: Option<ConnectionKey>,
    /// True once the node answered our Hello on this connection.
    greeted: bool,
    dialling: bool,
    next_dial: Instant,
    last_heard: Instant,
    last_hello: Instant,
    next_id: u64,
    hello_id: u64,
    pending: HashMap<u64, Pending>,
    /// What the subscription should ask for: the GUI's newest request.
    viz_want: Option<RequestToZebra>,
    /// The subscription last sent, and when; `None` when not subscribed.
    viz_sent: Option<(RequestToZebra, Instant)>,
    /// When the last update arrived.
    viz_heard: Instant,
    /// The updates applied so far.
    viz_mirror: VizMirror,
    /// Applied updates the GUI's channel had no room for yet, folded into one.
    viz_backlog: Option<ResponseFromZebra>,
}

/// `request` as a subscription: without the one-shot file actions, which the node ignores
/// (the bridge handles loading and exporting), so they do not count as a change.
fn subscription_of(mut request: RequestToZebra) -> RequestToZebra {
    request.load_instrs_path.clear();
    request.serialize_instrs_path.clear();
    request.view_instrs_path.clear();
    request.view_exit = false;
    request
}

/// Whether two subscriptions ask for the same thing.
fn same_subscription(a: &RequestToZebra, b: &RequestToZebra) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

impl ClientLoop {
    fn new(identity: IdentityKeyPair, endpoint: LockfreeEndpoint, address: STPAddress, shared: Arc<Shared>, cmds: mpsc::Receiver<Cmd>) -> Self {
        let now = Instant::now();
        ClientLoop {
            identity, endpoint, address, shared, cmds,
            peer: None, greeted: false, dialling: false,
            next_dial: now, last_heard: now, last_hello: now,
            next_id: 1, hello_id: 0, pending: HashMap::new(),
            viz_want: None, viz_sent: None, viz_heard: now,
            viz_mirror: VizMirror::default(), viz_backlog: None,
        }
    }

    fn set_status(&self, status: LinkStatus) {
        let mut s = self.shared.status.lock().unwrap();
        if *s != status {
            match &status {
                LinkStatus::Connected => println!("node link: connected to {:?}", self.address),
                LinkStatus::Down(why) => println!("node link: {why}; redialling"),
                LinkStatus::Connecting => {}
            }
            *s = status;
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn send(&mut self, id: u64, msg: ClientMsg) -> Option<Vec<u8>> {
        let bytes = crosslink_visualizer_link::encode(&ToNode { id, msg }).ok()?;
        if let Some(peer) = self.peer {
            let mut copy = bytes.clone();
            let _ = self.endpoint.try_send(peer, 0, Dscp::BestEffort, &mut copy);
        }
        Some(bytes)
    }

    fn lost(&mut self, why: String) {
        // Drop STP's own connection too: a restarted node is a new session, and STP keeps
        // resuming the old one otherwise.
        if let Some(peer) = self.peer.take() {
            let _ = self.endpoint.try_disconnect(peer);
        }
        self.greeted = false;
        self.dialling = false;
        // A new connection is a new subscription on the node.
        self.viz_sent = None;
        self.next_dial = Instant::now() + REDIAL_EVERY;
        // The node's answers to anything in flight are gone; resend after the redial.
        for p in self.pending.values_mut() { p.sent_at = None; }
        self.set_status(LinkStatus::Down(why));
    }

    fn run(mut self) {
        while !self.shared.stop.load(Ordering::Acquire) {
            let now = Instant::now();
            let mut busy = false;

            if self.peer.is_none() && !self.dialling && now >= self.next_dial {
                self.dialling = self.endpoint.try_connect(&self.identity, self.address.clone());
                if !self.dialling { self.next_dial = now + REDIAL_EVERY; }
            }

            while let Ok(cmd) = self.cmds.try_recv() {
                busy = true;
                match cmd {
                    Cmd::Request { msg, timeout, reply } => {
                        let id = self.id();
                        let connected = self.greeted;
                        let Some(bytes) = (if connected { self.send(id, msg) } else { crosslink_visualizer_link::encode(&ToNode { id, msg }).ok() }) else {
                            let _ = reply.send(Err("could not encode the request".into()));
                            continue;
                        };
                        self.pending.insert(id, Pending { bytes, sent_at: connected.then_some(now), deadline: now + timeout, reply });
                    }
                    Cmd::Viz(req) => self.viz_want = Some(subscription_of(req)),
                    Cmd::Disconnect(done) => {
                        self.say_goodbye();
                        let _ = done.send(());
                        return;
                    }
                }
            }

            while let Some(event) = self.endpoint.try_recv() {
                busy = true;
                match event {
                    Event::Connected { peer, .. } => {
                        self.peer = Some(peer);
                        self.dialling = false;
                        self.last_heard = now;
                        self.last_hello = now;
                        self.hello_id = self.id();
                        self.send(self.hello_id, ClientMsg::Hello { protocol_version: PROTOCOL_VERSION });
                    }
                    Event::ConnectFailed { reason, .. } => {
                        self.lost(format!("could not connect to {:?}: {reason:?}", self.address));
                    }
                    Event::Disconnected { peer, reason } => {
                        if Some(peer) == self.peer {
                            self.lost(format!("disconnected: {reason:?}"));
                        }
                    }
                    Event::ReceiveMaximum { .. } => {},
                    Event::Message { peer, data } => {
                        if Some(peer) != self.peer { continue; }
                        self.last_heard = now;
                        let Ok(FromNode { id, msg }) = crosslink_visualizer_link::decode::<FromNode>(&data) else {
                            continue;
                        };
                        match msg {
                            NodeMsg::Hello { protocol_version } => {
                                if protocol_version != PROTOCOL_VERSION {
                                    self.lost(format!("node speaks link protocol {protocol_version}, this wallet {PROTOCOL_VERSION}"));
                                    self.next_dial = now + Duration::from_secs(30);
                                    continue;
                                }
                                if !self.greeted {
                                    self.greeted = true;
                                    self.set_status(LinkStatus::Connected);
                                    // Everything waiting for the connection goes out now.
                                    let ids: Vec<u64> = self.pending.keys().copied().collect();
                                    for id in ids {
                                        let bytes = self.pending[&id].bytes.clone();
                                        self.resend(id, bytes, now);
                                    }
                                }
                            }
                            NodeMsg::VizUpdate(update) => {
                                if self.viz_sent.is_none() {
                                    continue; // a late one after unsubscribing
                                }
                                self.viz_heard = now;
                                if let Some(response) = self.viz_mirror.apply(update) {
                                    match self.viz_backlog.as_mut() {
                                        Some(backlog) => backlog.absorb(response),
                                        None => self.viz_backlog = Some(response),
                                    }
                                }
                                // Also when not applied: tells the node what this client holds.
                                let (stream, seq) = self.viz_mirror.position();
                                self.send(0, ClientMsg::VizAck { stream, seq });
                            }
                            other => {
                                if let Some(p) = self.pending.remove(&id) {
                                    let _ = p.reply.send(Ok(other));
                                }
                            }
                        }
                    }
                }
            }

            if self.peer.is_some() {
                if now.duration_since(self.last_heard) > KEEPALIVE_EVERY * 3 {
                    self.lost("the node stopped answering".into());
                } else if now.duration_since(self.last_hello) > if self.greeted { KEEPALIVE_EVERY } else { RESEND_EVERY } {
                    self.last_hello = now;
                    self.hello_id = self.id();
                    self.send(self.hello_id, ClientMsg::Hello { protocol_version: PROTOCOL_VERSION });
                }
            }

            self.drive_viz(now);

            let mut expired = Vec::new();
            let mut due = Vec::new();
            for (id, p) in &self.pending {
                if now >= p.deadline {
                    expired.push(*id);
                } else if self.greeted && p.sent_at.map_or(true, |t| now.duration_since(t) >= RESEND_EVERY) {
                    due.push(*id);
                }
            }
            for id in expired {
                if let Some(p) = self.pending.remove(&id) {
                    let why = if self.greeted { "the node did not answer in time" } else { "not connected to the node" };
                    let _ = p.reply.send(Err(format!("{why} ({:?})", self.address)));
                }
            }
            for id in due {
                let bytes = self.pending[&id].bytes.clone();
                self.resend(id, bytes, now);
            }

            if !busy {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        self.endpoint.close();
    }

    /// Tells the node this connection is over, gives the pump a moment to carry it, then
    /// drops the connection and stops the pump.
    fn say_goodbye(&mut self) {
        if let Some(peer) = self.peer.take() {
            let id = self.id();
            // Twice, as a message can be lost; the node ignores the second.
            for _ in 0..2 {
                if let Ok(mut bytes) = crosslink_visualizer_link::encode(&ToNode { id, msg: ClientMsg::Disconnect }) {
                    let _ = self.endpoint.try_send(peer, 0, Dscp::BestEffort, &mut bytes);
                }
            }
            std::thread::sleep(GOODBYE_GRACE);
            let _ = self.endpoint.try_disconnect(peer);
        }
        self.shared.stop.store(true, Ordering::Release);
        self.endpoint.close();
    }

    /// Subscribes, resubscribes or unsubscribes as needed, and hands applied updates to the GUI.
    fn drive_viz(&mut self, now: Instant) {
        if !self.shared.viz_enabled.load(Ordering::Relaxed) {
            if self.viz_sent.take().is_some() {
                self.send(0, ClientMsg::VizUnsubscribe);
            }
            self.viz_want = None;
            self.viz_mirror.clear();
            self.viz_backlog = None;
            return;
        }
        if self.greeted {
            if let Some(want) = &self.viz_want {
                let due = match &self.viz_sent {
                    None => true,
                    Some((sent, at)) => {
                        !same_subscription(sent, want)
                            || now.duration_since(*at) >= KEEPALIVE_EVERY
                            || (self.viz_heard < *at && now.duration_since(*at) >= VIZ_RESUBSCRIBE)
                    }
                };
                if due {
                    let request = want.clone();
                    let (stream, seq) = self.viz_mirror.position();
                    self.send(0, ClientMsg::VizSubscribe { request: request.clone(), stream, seq });
                    self.viz_sent = Some((request, now));
                }
            }
        }
        if let Some(response) = self.viz_backlog.take() {
            if let Some(out) = self.shared.viz_out.lock().unwrap().as_ref() {
                if let Err(mpsc::TrySendError::Full(response)) = out.try_send(response) {
                    self.viz_backlog = Some(response);
                }
            }
        }
    }

    fn resend(&mut self, id: u64, mut bytes: Vec<u8>, now: Instant) {
        if let Some(peer) = self.peer {
            let _ = self.endpoint.try_send(peer, 0, Dscp::BestEffort, &mut bytes);
        }
        if let Some(p) = self.pending.get_mut(&id) {
            p.sent_at = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscription_ignores_the_one_shot_actions() {
        let mut older = RequestToZebra::_0();
        older.bc_want_below = 10;
        let mut newer = RequestToZebra::_0();
        newer.bc_want_below = 10;
        newer.view_instrs_path = "a.zeccltf".into();
        newer.load_instrs_path = "b.zeccltf".into();
        assert!(same_subscription(&subscription_of(older), &subscription_of(newer.clone())));
        newer.bc_want_below = 20;
        assert!(!same_subscription(&RequestToZebra::_0(), &subscription_of(newer)));
    }
}
