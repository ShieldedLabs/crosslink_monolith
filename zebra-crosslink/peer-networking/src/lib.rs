//! Crosslink peer discovery, connection selection, and session protocol over STP.

mod discovery;
mod protocol;
pub mod isolation;
pub mod records;
pub mod replacement;
pub mod record_file;

pub use discovery::{
    address_bucket, initial_peer, InitialPeer, PeerAction, PeerManager, PeerOrigin,
    RecentPeerAddress, CRYPTO_MAGIC, MAX_ADDRESSES_PER_SENDER,
    MAX_ALLEGED_ADDRESS_MAP_STORAGE_SIZE, MAX_PEERS_PER_BUCKET,
    MAX_RECENT_ADDRESS_MAP_STORAGE_SIZE, MAX_RECENT_BUCKETS, MAX_SENDER_BUCKETS,
};
pub use protocol::{
    PeerProtocol, CAPABILITY_BLOCKS_WITHOUT_SIGNATURES, CAPABILITY_CERTIFICATE_PROOFS,
    CAPABILITY_FLYCLIENT, PACKET_TYPE_HELLO, PACKET_TYPE_PEER_ADDRESS_LIST,
    PACKET_TYPE_TRY_HOLE_PUNCH, PACKET_TYPE_WANT_HOLE_PUNCH, PROTOCOL_VERSION,
};
