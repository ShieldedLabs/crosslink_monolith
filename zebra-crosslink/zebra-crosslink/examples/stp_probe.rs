//! Connects to a node's STP endpoint as a wallet would: Hello, Discover, one visualizer
//! response and a control call (FinalizerPubKey), resending unanswered requests.
//!
//! cargo run -p zebra-crosslink --example stp_probe -- '<node STP address>' [client seed text] [mine|nomine]
//!
//! `mine`/`nomine` also sends a SetMining control call.
//!
//! The client's STP address is printed first, for the node's `crosslink.stp_control_keys`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crosslink_link::{ClientMsg, ControlCmd, FromNode, NodeMsg, ToNode, PROTOCOL_VERSION};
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
    let keypair = zebra_crosslink::stp_service::identity_from_text(&seed);

    let (mut pump, mut endpoint) = new_pump_with_options(
        vec![keypair.clone()],
        0,
        None,
        (1_000_000, 512 * 1024, 256 * 1024 * 1024),
        crosslink_link::MAX_MESSAGE_SIZE,
        NetworkThreadOptions {
            application_protocols: vec![crosslink_link::STP_APP_PROTOCOL],
            send_queue_count: 1,
            ..Default::default()
        },
    );
    std::thread::spawn(move || loop {
        pump.run_for(Duration::from_millis(50));
    });
    println!(
        "client STP address: {:?}",
        zebra_crosslink::stp_service::stp_address("127.0.0.1:1".parse().unwrap(), &keypair)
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

    let mut viz = crosslink_link::viz::RequestToZebra::_0();
    viz.bft_want_height = u64::MAX;
    let mut outstanding: BTreeMap<u64, ClientMsg> = BTreeMap::from([
        (1, ClientMsg::Hello { protocol_version: PROTOCOL_VERSION }),
        (2, ClientMsg::Discover),
        (3, ClientMsg::Viz(viz)),
        (4, ClientMsg::Control(ControlCmd::FinalizerPubKey)),
    ]);
    if let Some(on) = set_mining {
        outstanding.insert(5, ClientMsg::Control(ControlCmd::SetMining(on)));
    }
    let mut last_send = Instant::now() - Duration::from_secs(10);
    while !outstanding.is_empty() {
        assert!(Instant::now() < deadline, "unanswered: {:?}", outstanding.keys());
        if last_send.elapsed() > Duration::from_secs(2) {
            for (&id, msg) in &outstanding {
                let mut bytes = crosslink_link::encode(&ToNode { id, msg: msg.clone() }).unwrap();
                endpoint.try_send(peer, 0, Dscp::BestEffort, &mut bytes);
            }
            last_send = Instant::now();
        }
        match endpoint.try_recv() {
            Some(Event::Message { data, .. }) => {
                let reply: FromNode = crosslink_link::decode(&data).expect("undecodable reply");
                let text = match &reply.msg {
                    NodeMsg::Viz(response) => format!(
                        "Viz: {} PoW blocks, {} TFCs, bc_tip_height {}, bft_tip_height {}",
                        response.bc_blocks.len(),
                        response.tfcs.len(),
                        response.bc_tip_height,
                        response.bft_tip_height
                    ),
                    NodeMsg::Error(err) if reply.id == 3 => {
                        println!("{}: Error {err} (asking again)", reply.id);
                        continue;
                    }
                    NodeMsg::Hello { protocol_version } => format!("Hello v{protocol_version}"),
                    NodeMsg::Discovery(discovery) => format!("{discovery:?}"),
                    NodeMsg::ControlResult(result) => format!("{result:?}"),
                    NodeMsg::Error(err) => format!("Error {err}"),
                };
                if outstanding.remove(&reply.id).is_some() {
                    println!("{}: {text}", reply.id);
                }
            }
            Some(Event::Disconnected { reason, .. }) => panic!("disconnected: {reason:?}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    println!("all answered");
}
