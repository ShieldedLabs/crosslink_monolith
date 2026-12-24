//! Finite correspondence through actual runtime HELLO and status handling.
use super::*;
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
#[path = "../../../../formal/consensus/admission/status_admission.rs"]
mod spec;

#[test]
fn status_admission_correspondence_current_roster_and_sequence() {
    let mut checked = 0;
    for current in [false, true] {
        for next_only in [false, true] {
            for previous in [None, Some(0), Some(1)] {
                for sequence in 0..=2 {
                    for request in [None, Some(0), Some(1), Some(2)] {
                        let (config, _, mut engine, mut events, mut network) =
                            tests::metrics_fixture();
                        let signer = SigningKey::from([if current { 2 } else { 3 }; 32]);
                        let hot = PublicKey::Ed25519(VerificationKeyBytes::from(&signer).into());
                        let identity = PubKeyID(crate::engine::single_key_identity(&hot));
                        let next: Arc<[(PubKeyID, PublicKey)]> = if next_only {
                            vec![(identity, hot)].into()
                        } else {
                            vec![].into()
                        };
                        network.set_rosters(&config.initial_roster, next);
                        let connection = network.peers[0].address.connection_key();
                        let hello = hello_packet(&signer, &network.peers[0].handshake);
                        network
                            .pull
                            .received_unreliable_messages
                            .push_back((connection, hello));
                        network
                            .receive(
                                &mut engine,
                                &config,
                                &mut events,
                                config.initial_roster[0].pub_key,
                                0,
                            )
                            .unwrap();
                        assert_eq!(network.peers[0].member.is_some(), current);
                        if !current && next_only {
                            assert!(network.finalizers.contains_key(&identity));
                        }
                        network.peers[0].last_sequence = previous;
                        network.peers[0].last_height = BftHeight64(0);
                        let before = config.metrics.as_ref().unwrap().snapshot();
                        let status = wire::encode_status(wire::WireStatus {
                            sequence,
                            request,
                            snapshot: engine.status().unwrap(),
                        })
                        .unwrap();
                        let bytes = status.len() as u64;
                        network
                            .pull
                            .received_unreliable_messages
                            .push_back((connection, status));
                        network
                            .receive(
                                &mut engine,
                                &config,
                                &mut events,
                                config.initial_roster[0].pub_key,
                                1,
                            )
                            .unwrap();
                        let after = config.metrics.as_ref().unwrap().snapshot();
                        let accepted = spec::accepted(current, previous, sequence, request);
                        assert_eq!(
                            after.processed.messages - before.processed.messages,
                            u64::from(accepted),
                            "current={current}, next={next_only}, previous={previous:?}, sequence={sequence}, request={request:?}"
                        );
                        assert_eq!(
                            after.rejected.bytes - before.rejected.bytes,
                            if accepted { 0 } else { bytes }
                        );
                        assert_eq!(
                            network.peers[0].last_sequence,
                            if accepted { Some(sequence) } else { previous }
                        );
                        assert_eq!(
                            network.peers[0].last_height,
                            if accepted {
                                engine.status().unwrap().height
                            } else {
                                BftHeight64(0)
                            }
                        );
                        assert_eq!(network.rx_usage, [ReceiveUsage::default(); 2]);
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 144);
}
