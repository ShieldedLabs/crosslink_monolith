use std::collections::HashSet;

use tenderlink::stp::{ConnectionKey, STPAddress};
use tenderlink::{SliceRead, SliceWrite, STP_ADDRESS_SERIALIZED_SIZE};

/// Packet ID for address gossip.
pub const PACKET_TYPE_PEER_ADDRESS_LIST: u8 = 0x04;
/// Packet ID for a request to relay a hole punch.
pub const PACKET_TYPE_WANT_HOLE_PUNCH: u8 = 0x05;
/// Packet ID for a relayed hole-punch request.
pub const PACKET_TYPE_TRY_HOLE_PUNCH: u8 = 0x06;
/// Packet ID for the version and capabilities announcement.
pub const PACKET_TYPE_HELLO: u8 = 0x07;

/// This node's protocol version and capabilities, sent once per connection (`HELLO`), so a
/// peer can tell a message from a newer protocol apart from a malformed one.
pub const PROTOCOL_VERSION: u16 = 1;
/// Speaks Crosslink's extensions to the base protocol (types 0x40..=0x7F).
const CAPABILITY_CROSSLINK: u64 = 1 << 0;
/// Answers FLY_TIP_REQ and FLY_PROOF_REQ.
pub const CAPABILITY_FLYCLIENT: u64 = 1 << 2;
/// Reads requests for proofs of certificates (0x47), for decided TFCs without signatures (0x49)
/// and for signatures by digest (0x4B), and answers those it can.
pub const CAPABILITY_CERTIFICATE_PROOFS: u64 = 1 << 3;
/// Answers requests for PoW blocks without their certificate's signatures (0x4D).
pub const CAPABILITY_BLOCKS_WITHOUT_SIGNATURES: u64 = 1 << 4;
const OUR_CAPABILITIES: u64 =
    CAPABILITY_CROSSLINK | CAPABILITY_FLYCLIENT | CAPABILITY_CERTIFICATE_PROOFS | CAPABILITY_BLOCKS_WITHOUT_SIGNATURES;

fn hello_packet() -> Vec<u8> {
    let mut out = vec![PACKET_TYPE_HELLO];
    out.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    out.extend_from_slice(&OUR_CAPABILITIES.to_le_bytes());
    out
}

/// A HELLO body: (version, capabilities). A newer version may append fields, so trailing
/// bytes are allowed.
pub(crate) fn read_hello(body: &[u8]) -> Option<(u16, u64)> {
    let version = u16::from_le_bytes(body.get(0..2)?.try_into().ok()?);
    let capabilities = u64::from_le_bytes(body.get(2..10)?.try_into().ok()?);
    Some((version, capabilities))
}

/// Version information and unknown packet diagnostics for a connected peer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PeerProtocol {
    hello: Option<(u16, u64)>,
    unknown_types_logged: [u64; 4],
}

impl PeerProtocol {
    /// Record the advertised version and capabilities, if the HELLO body is complete.
    pub fn receive_hello(&mut self, body: &[u8]) -> Option<(u16, u64)> {
        let hello = read_hello(body)?;
        self.hello = Some(hello);
        Some(hello)
    }

    /// The peer's advertised protocol version, once we have received its HELLO.
    pub fn version(&self) -> Option<u16> {
        self.hello.map(|(version, _)| version)
    }

    /// Advertised capabilities, or zero before HELLO.
    pub fn capabilities(&self) -> u64 {
        self.hello.map_or(0, |(_, capabilities)| capabilities)
    }

    /// Whether this is the first packet of this unrecognized type from this peer.
    pub fn first_unknown(&mut self, packet_type: u8) -> bool {
        let (word, bit) = (usize::from(packet_type) / 64, 1u64 << (packet_type % 64));
        let first = self.unknown_types_logged[word] & bit == 0;
        self.unknown_types_logged[word] |= bit;
        first
    }
}

pub(crate) fn read_address_list(body: &[u8]) -> Option<HashSet<STPAddress>> {
    body.chunks_exact(STP_ADDRESS_SERIALIZED_SIZE)
        .map(|mut chunk| STPAddress::read_from(&mut chunk))
        .collect()
}

pub(crate) fn address_list_packet<const N: usize>(addresses: HashSet<STPAddress>) -> Vec<u8> {
    let mut buffer = [0; N];
    let mut offset = PACKET_TYPE_PEER_ADDRESS_LIST.write_to(&mut buffer);
    for address in addresses {
        offset += address.write_to(&mut buffer[offset..]);
    }
    buffer[..offset].to_vec()
}

pub(crate) fn want_hole_punch(key: ConnectionKey) -> Vec<u8> {
    hole_punch_packet(PACKET_TYPE_WANT_HOLE_PUNCH, &key)
}

pub(crate) fn try_hole_punch(address: &STPAddress) -> Vec<u8> {
    hole_punch_packet(PACKET_TYPE_TRY_HOLE_PUNCH, address)
}

fn hole_punch_packet(packet_type: u8, body: &impl SliceWrite) -> Vec<u8> {
    let mut buffer = [0; 1 + STP_ADDRESS_SERIALIZED_SIZE];
    let mut offset = packet_type.write_to(&mut buffer);
    offset += body.write_to(&mut buffer[offset..]);
    buffer[..offset].to_vec()
}

#[derive(Default)]
pub(crate) struct HelloSessions(HashSet<(ConnectionKey, [u8; 64])>);

impl HelloSessions {
    pub(crate) fn queue(
        &mut self,
        connections: impl Iterator<Item = (ConnectionKey, [u8; 64])>,
        outbound: &mut Vec<(ConnectionKey, Vec<u8>)>,
    ) {
        let live: HashSet<_> = connections.collect();
        self.0.retain(|session| live.contains(session));
        for session in live {
            if self.0.insert(session) {
                outbound.push((session.0, hello_packet()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_is_sent_once_for_each_live_handshake() {
        let mut sessions = HelloSessions::default();
        let mut packets = Vec::new();
        let key = ConnectionKey {
            ip: std::net::Ipv6Addr::LOCALHOST,
            port: 12001,
            key_15_bits: 0,
        };

        sessions.queue([(key, [1; 64])].into_iter(), &mut packets);
        sessions.queue([(key, [1; 64])].into_iter(), &mut packets);
        assert_eq!(packets, [(key, hello_packet())]);

        packets.clear();
        sessions.queue([(key, [2; 64])].into_iter(), &mut packets);
        assert_eq!(packets, [(key, hello_packet())]);

        packets.clear();
        sessions.queue(std::iter::empty(), &mut packets);
        sessions.queue([(key, [2; 64])].into_iter(), &mut packets);
        assert_eq!(packets, [(key, hello_packet())]);
    }

    #[test]
    fn hello_round_trips_and_a_newer_longer_one_still_reads() {
        let hello = hello_packet();
        assert_eq!(hello[0], PACKET_TYPE_HELLO);
        let mut peer = PeerProtocol::default();
        assert_eq!(peer.capabilities(), 0);
        peer.receive_hello(&hello[1..]).unwrap();
        assert_eq!(
            peer.capabilities(),
            0b1_1101,
            "Crosslink, FlyClient, certificate proofs and blocks without signatures"
        );
        assert_eq!(
            read_hello(&hello[1..]),
            Some((PROTOCOL_VERSION, OUR_CAPABILITIES))
        );
        let mut newer = hello.clone();
        newer.extend_from_slice(&[9; 5]);
        assert_eq!(
            read_hello(&newer[1..]),
            Some((PROTOCOL_VERSION, OUR_CAPABILITIES))
        );
        assert_eq!(read_hello(&hello[1..hello.len() - 1]), None);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(2048))]

        /// Any 10 bytes are a HELLO, whatever follows (a newer version's fields); fewer are not.
        #[test]
        fn a_hello_reads_its_first_ten_bytes_and_ignores_the_rest(body in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..64)) {
            let expected = (body.len() >= 10).then(|| (u16::from_le_bytes([body[0], body[1]]), u64::from_le_bytes(body[2..10].try_into().unwrap())));
            proptest::prop_assert_eq!(read_hello(&body), expected);
        }

        /// Ours, with anything a newer version might append, reads as ours.
        #[test]
        fn our_hello_reads_back_whatever_a_newer_version_appends(appended in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..64)) {
            let mut hello = hello_packet();
            proptest::prop_assert_eq!(hello.len(), 1 + 2 + 8);
            hello.extend_from_slice(&appended);
            proptest::prop_assert_eq!(read_hello(&hello[1..]), Some((PROTOCOL_VERSION, OUR_CAPABILITIES)));
        }
    }
}
