//! Live handover fixture peer. The configured receiver runs the ordinary BFT transport service.
use super::{synthetic_finalizer_key, NodeHandle, NATIVE_REPAIR_DIR_ENV, NODE_ANSWER_WAIT};
use std::{
    net::UdpSocket,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use tenderlink::{
    engine::{runtime::hello_packet, wire},
    transport::{
        application_id, Consumer, ConsumerHandle, NetworkThreadPush, SharedTransport,
        TransportLimits,
    },
    STPAddress,
};

struct Relay {
    handle: ConsumerHandle,
    server: STPAddress,
    epoch: Option<[u8; 64]>,
}
static RELAY: Mutex<Option<Relay>> = Mutex::new(None);

pub(super) fn enabled() -> bool {
    *crate::crosslink::TEST_NAME.lock().unwrap() == super::NATIVE_LIVE_HANDOVER_CASE
}

impl Relay {
    fn new(node: &NodeHandle) -> Result<Self, String> {
        let directory =
            std::env::var_os(NATIVE_REPAIR_DIR_ENV).ok_or("missing native repair directory")?;
        let nodes: serde_json::Value = serde_json::from_slice(
            &std::fs::read(PathBuf::from(directory).join("nodes.json"))
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let server = STPAddress::parse(
            nodes["receiver_address"]
                .as_str()
                .ok_or("missing receiver address")?,
        )
        .ok_or("invalid receiver address")?;
        let key = tenderlink::new_keypair_from_connect_magic1_with_seed(
            tenderlink::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
            *blake3::hash(b"native handover live relay").as_bytes(),
        )
        .ok_or("cannot create fixture transport identity")?;
        let socket = UdpSocket::bind("[::1]:0").map_err(|e| e.to_string())?;
        let port = socket.local_addr().map_err(|e| e.to_string())?.port();
        drop(socket);
        let handle = SharedTransport::with_bind_ip(
            vec![key],
            port,
            None,
            (1_000_000, 512 * 1024, 8 << 20),
            TransportLimits {
                application_id: application_id(node.network.magic().0),
                ..Default::default()
            },
            std::net::Ipv6Addr::LOCALHOST.into(),
        )
        .attach(Consumer::Bft);
        Ok(Self {
            handle,
            server,
            epoch: None,
        })
    }

    async fn authenticate(&mut self, signer: u64) -> Result<[u8; 64], String> {
        let key = self.server.connection_key();
        let mut push = NetworkThreadPush {
            initiate_connections: vec![self.server.clone()],
            ..Default::default()
        };
        let deadline = Instant::now() + NODE_ANSWER_WAIT;
        let mut last_hello = None;
        loop {
            let pull = self
                .handle
                .service(std::mem::take(&mut push))
                .ok_or("live relay transport stopped")?;
            if let Some((_, epoch)) = pull
                .current_connections
                .iter()
                .find(|(addr, _)| addr.connection_key() == key)
            {
                if self.epoch.is_some_and(|previous| previous != *epoch) {
                    return Err("live peer session changed during authentication".into());
                }
                self.epoch = Some(*epoch);
                // The production runtime sends its status only to seated roster members.
                if pull
                    .received_unreliable_messages
                    .iter()
                    .any(|(peer, frame)| {
                        *peer == key
                            && wire::decode_status(frame)
                                .is_ok_and(|s| s.snapshot.height.0 == 4 && s.snapshot.round == 0)
                    })
                {
                    return Ok(*epoch);
                }
                if last_hello.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(100)) {
                    push.send_unreliable
                        .push((key, hello_packet(synthetic_finalizer_key(signer), epoch)));
                    last_hello = Some(Instant::now());
                }
            }
            push.wanted_connections = pull.current_connections;
            if Instant::now() >= deadline {
                return Err(format!(
                    "timed out awaiting authenticated live status, session={}",
                    self.epoch.is_some()
                ));
            }
            // Make the receiver's periodic status send eligible while its test clock is paused.
            tenderlink::wake_engine();
            zebra_debug_time::advance_instant(Duration::from_millis(5));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

pub(super) async fn deliver(
    node: &NodeHandle,
    signer: u64,
    mut packets: Vec<Vec<u8>>,
) -> Result<String, String> {
    if packets.len() != 1 {
        return Err("native handover expects one complete frame per instruction".into());
    }
    let packet = packets.pop().unwrap();
    if packet.first() != Some(&wire::FRAME_TAG) {
        return Err("expected a live frame".into());
    }
    let previous = RELAY.lock().unwrap().take();
    let mut relay = match previous {
        Some(relay) => relay,
        None => Relay::new(node)?,
    };
    let epoch = match relay.epoch {
        Some(epoch) => epoch,
        None => relay.authenticate(signer).await?,
    };
    let message = format!(
        "NATIVE_LIVE {} {} {}",
        blake3::hash(&epoch).to_hex(),
        packet.len(),
        blake3::hash(&packet).to_hex()
    );
    let key = relay.server.connection_key();
    let wanted_connections = vec![(relay.server.clone(), epoch)];
    let mut push = NetworkThreadPush {
        wanted_connections: wanted_connections.clone(),
        send_unreliable: vec![(key, packet)],
        ..Default::default()
    };
    let until = Instant::now() + Duration::from_millis(100);
    loop {
        let pull = relay
            .handle
            .service(std::mem::take(&mut push))
            .ok_or("live relay transport stopped")?;
        if !pull
            .current_connections
            .iter()
            .any(|(addr, token)| addr.connection_key() == key && *token == epoch)
        {
            return Err("live peer lost its authenticated session".into());
        }
        tenderlink::wake_engine();
        if Instant::now() >= until {
            break;
        }
        push.wanted_connections = wanted_connections.clone();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    *RELAY.lock().unwrap() = Some(relay);
    Ok(message)
}
