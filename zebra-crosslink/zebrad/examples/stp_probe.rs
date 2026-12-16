//! Connects to a node's STP endpoint as a wallet would: Hello, Discover, a visualizer
//! subscription's first update and a control call (FinalizerPubKey), resending unanswered requests. Then calls
//! GetLightdInfo on the discovered gRPC port, over TLS pinned to the discovered certificate.
//!
//! cargo run -p zebrad --example stp_probe -- '<node STP address>' [client seed text] [mine|nomine]
//!
//! `mine`/`nomine` also sends a SetMining control call.
//!
//! The client's STP address is printed first, for the node's `stp.control_keys`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crosslink_visualizer_link::{ClientMsg, ControlCmd, FromNode, NodeMsg, ToNode, PROTOCOL_VERSION};
use shielded_transport_pigeon::pump::Event;
use shielded_transport_pigeon::stp::{new_pump_with_options, Dscp, NetworkThreadOptions, STPAddress};

fn main() {
    let mut args = std::env::args().skip(1);
    let node = args.next().expect("usage: stp_probe '<node STP address>' [client seed text]");
    let node = STPAddress::parse(&node).expect("not an STP address");
    let seed = args.next().unwrap_or_else(|| format!("stp_probe {:?}", Instant::now()));
    let set_mining = match args.next().as_deref() {
        Some("mine") => Some(true),
        Some("nomine") => Some(false),
        None => None,
        Some(other) => panic!("unknown argument {other:?}"),
    };
    let keypair = zebrad::crosslink::identity_from_text(&seed);

    let (mut pump, mut endpoint) = new_pump_with_options(
        vec![keypair.clone()],
        0,
        None,
        (1_000_000, 512 * 1024, 256 * 1024 * 1024),
        crosslink_visualizer_link::MAX_MESSAGE_SIZE,
        NetworkThreadOptions {
            application_protocols: vec![crosslink_visualizer_link::STP_APP_PROTOCOL],
            send_queue_count: 1,
            ..Default::default()
        },
    );
    std::thread::spawn(move || loop {
        pump.run_for(Duration::from_millis(50));
    });
    println!(
        "client STP address: {:?}",
        zebrad::crosslink::stp_address("127.0.0.1:1".parse().unwrap(), &keypair)
    );

    assert!(endpoint.try_connect(node.clone()), "try_connect refused");
    let deadline = Instant::now() + Duration::from_secs(60);
    let peer = loop {
        assert!(Instant::now() < deadline, "no connection");
        match endpoint.try_recv() {
            Some(Event::Connected { peer, .. }) => break peer,
            Some(Event::ConnectFailed { reason, .. }) => panic!("connect failed: {reason:?}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    println!("connected");

    let mut viz = crosslink_visualizer_link::viz::RequestToZebra::_0();
    viz.bft_want_height = u64::MAX;
    let mut outstanding: BTreeMap<u64, ClientMsg> = BTreeMap::from([
        (1, ClientMsg::Hello { protocol_version: PROTOCOL_VERSION }),
        (2, ClientMsg::Discover),
        (3, ClientMsg::VizSubscribe { request: viz, stream: 0, seq: 0 }),
        (4, ClientMsg::Control(ControlCmd::FinalizerPubKey)),
    ]);
    if let Some(on) = set_mining {
        outstanding.insert(5, ClientMsg::Control(ControlCmd::SetMining(on)));
    }
    let mut discovered = None;
    let mut last_send = Instant::now() - Duration::from_secs(10);
    while !outstanding.is_empty() {
        assert!(Instant::now() < deadline, "unanswered: {:?}", outstanding.keys());
        if last_send.elapsed() > Duration::from_secs(2) {
            for (&id, msg) in &outstanding {
                let mut bytes = crosslink_visualizer_link::encode(&ToNode { id, msg: msg.clone() }).unwrap();
                endpoint.try_send(peer, 0, Dscp::BestEffort, &mut bytes);
            }
            last_send = Instant::now();
        }
        match endpoint.try_recv() {
            Some(Event::Message { data, .. }) => {
                let reply: FromNode = crosslink_visualizer_link::decode(&data).expect("undecodable reply");
                // Visualizer updates are pushed with id 0, so the first one answers the subscription.
                let id = if matches!(reply.msg, NodeMsg::VizUpdate(_)) { 3 } else { reply.id };
                let text = match &reply.msg {
                    NodeMsg::VizUpdate(update) => format!(
                        "VizUpdate: stream {}, seq {}, base {}, {} PoW blocks, {} TFCs, {} parts",
                        update.stream,
                        update.seq,
                        update.base,
                        update.bc_blocks.len(),
                        update.tfcs.len(),
                        update.parts.len()
                    ),
                    NodeMsg::Error(err) if reply.id == 3 => {
                        println!("{}: Error {err} (asking again)", reply.id);
                        continue;
                    }
                    NodeMsg::Hello { protocol_version } => format!("Hello v{protocol_version}"),
                    NodeMsg::Discovery(discovery) => {
                        discovered = Some(discovery.clone());
                        format!(
                            "Discovery {{ grpc_port: {}, tls_cert_der: {}, tls_server_name: {:?}, network: {:?}, node_version: {:?} }}",
                            discovery.grpc_port,
                            discovery.tls_cert_der.as_ref().map_or("none".to_owned(), |der| format!("{} bytes", der.len())),
                            discovery.tls_server_name,
                            discovery.network,
                            discovery.node_version
                        )
                    }
                    NodeMsg::ControlResult(result) => format!("{result:?}"),
                    NodeMsg::Error(err) => format!("Error {err}"),
                };
                if outstanding.remove(&id).is_some() {
                    println!("{id}: {text}");
                }
            }
            Some(Event::Disconnected { reason, .. }) => panic!("disconnected: {reason:?}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    println!("all answered");

    let discovery = discovered.expect("discovered");
    let host = match node.ip.to_ipv4_mapped() {
        Some(ip) => ip.to_string(),
        None => format!("[{}]", node.ip),
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        use tonic::transport::{Certificate, Channel, ClientTlsConfig};
        use zcash_client_backend::proto::service::{compact_tx_streamer_client::CompactTxStreamerClient, Empty};
        let channel = match &discovery.tls_cert_der {
            Some(der) => {
                let pem = format!(
                    "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
                    base64_lines(der)
                );
                let tls = ClientTlsConfig::new()
                    .ca_certificate(Certificate::from_pem(pem))
                    .domain_name(discovery.tls_server_name.clone());
                Channel::from_shared(format!("https://{host}:{}", discovery.grpc_port))
                    .unwrap()
                    .tls_config(tls)
                    .unwrap()
                    .connect()
                    .await
                    .expect("TLS connection with the pinned certificate")
            }
            None => Channel::from_shared(format!("http://{host}:{}", discovery.grpc_port))
                .unwrap()
                .connect()
                .await
                .expect("plain-text connection"),
        };
        let info = CompactTxStreamerClient::new(channel)
            .get_lightd_info(Empty {})
            .await
            .expect("GetLightdInfo")
            .into_inner();
        println!(
            "GetLightdInfo over {}: chain {:?}, block height {}",
            if discovery.tls_cert_der.is_some() { "pinned TLS" } else { "plain text" },
            info.chain_name,
            info.block_height
        );
    });
}

/// Standard base64 in 64-character lines, for PEM.
fn base64_lines(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out.as_bytes().chunks(64).map(|line| std::str::from_utf8(line).unwrap()).collect::<Vec<_>>().join("\n")
}
