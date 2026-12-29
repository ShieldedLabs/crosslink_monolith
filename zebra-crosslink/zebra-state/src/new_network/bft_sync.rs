//! Decided TFCs as sync data: what a node catching up fetches from its PoW peers, so the
//! decided chain arrives as fast as the PoW blocks that cite it instead of one height per
//! tenderlink status exchange.
//!
//! Three messages, all on new_network's STP connections:
//! - `BFT_STATUS`: how many decided heights the sender holds (its BFT chain length).
//! - `BFT_REQ`: a range of heights wanted.
//! - `BFT_DECISIONS`: consecutive decided heights from the requested start, each its block and
//!   its certificate. A block carries a certificate for the height below, whose signatures are
//!   mostly those of the decision before it, so each signature that repeats travels once.
//!
//! Two more go to peers that announce certificate proofs, and carry the same with every certificate
//! without its signatures: `BFT_REQ_WITHOUT_SIGNATURES` and `BFT_DECISIONS_WITHOUT_SIGNATURES`.
//!
//! A decision fetched this way is data, not a vote: the receiver checks it exactly as a
//! force-fed decision (bft.rs `BftRequest::ForceFeed`) and additionally requires its certificate
//! to carry a quorum of the height's roster.

use zcash_primitives::bft::scheme::TaggedSignature;
use zcash_primitives::bft::{BftHeight64, Certificate, FatPointerToTFC, CERTIFICATE_SEATS, SIGNER_BITMAP_LEN, TFC};

use super::{
    PACKET_TYPE_BFT_DECISIONS, PACKET_TYPE_BFT_DECISIONS_WITHOUT_SIGNATURES, PACKET_TYPE_BFT_REQ, PACKET_TYPE_BFT_REQ_WITHOUT_SIGNATURES,
    PACKET_TYPE_BFT_STATUS,
};

/// Most decided heights one request may ask for, and one response may carry.
pub const MAX_DECISIONS_PER_MESSAGE: u16 = 64;

/// A response stops adding decisions once it reaches this many bytes, well under the transport's
/// 4 MiB message limit (`tenderlink::transport::MAX_MESSAGE_SIZE`). One decision of a full roster,
/// with its own certificate's signatures and its parent's, is up to about 1.4 MB.
pub const DECISIONS_MESSAGE_BUDGET: usize = 2 << 20;

/// One decided height as it travels between peers.
#[derive(Clone, Debug, PartialEq)]
pub struct WireDecision {
    pub height: BftHeight64,
    pub block: TFC,
    pub fat_pointer: FatPointerToTFC,
}

impl WireDecision {
    /// Whether both certificates, its own and its parent's, have their signatures.
    pub fn holds_signatures(&self) -> bool {
        self.fat_pointer.certificate.holds_signatures() && self.block.previous_block_fat_ptr.certificate.holds_signatures()
    }
}

pub fn bft_status_packet(decided_len: u64) -> Vec<u8> {
    let mut out = vec![PACKET_TYPE_BFT_STATUS];
    out.extend_from_slice(&decided_len.to_le_bytes());
    out
}

pub fn bft_req_packet(from: u64, count: u16) -> Vec<u8> {
    let mut out = vec![PACKET_TYPE_BFT_REQ];
    out.extend_from_slice(&from.to_le_bytes());
    out.extend_from_slice(&count.min(MAX_DECISIONS_PER_MESSAGE).to_le_bytes());
    out
}

/// [`bft_req_packet`] for decisions without signatures. [`read_bft_req`] reads its body.
pub fn bft_req_without_signatures_packet(from: u64, count: u16) -> Vec<u8> {
    let mut out = bft_req_packet(from, count);
    out[0] = PACKET_TYPE_BFT_REQ_WITHOUT_SIGNATURES;
    out
}

/// Encode consecutive decisions, stopping before the one that would pass the byte budget (the
/// first is always included, so a large decision still travels alone). Each is its height
/// (u64 LE), its block with nobody signed in the parent's certificate (u32 LE length and bytes),
/// the parent's certificate ([`write_parent_certificate`]), and its fat pointer (u32 LE length and
/// bytes). Every certificate must have its signatures.
pub fn bft_decisions_packet<'a>(decisions: impl IntoIterator<Item = (BftHeight64, &'a TFC, &'a FatPointerToTFC)>) -> Vec<u8> {
    let write_block = |out: &mut Vec<u8>, block: &TFC, earlier: Option<&Certificate>| {
        write_with_length(out, &unsigned_block_bytes(block));
        write_parent_certificate(out, &block.previous_block_fat_ptr.certificate, earlier);
    };
    decisions_packet(PACKET_TYPE_BFT_DECISIONS, decisions, write_block, FatPointerToTFC::to_bytes)
}

/// [`bft_decisions_packet`] with each certificate as its signers and the digest of its signatures,
/// whether or not the signatures are here, and the parent's certificate inside the block.
pub fn bft_decisions_without_signatures_packet<'a>(decisions: impl IntoIterator<Item = (BftHeight64, &'a TFC, &'a FatPointerToTFC)>) -> Vec<u8> {
    let write_block = |out: &mut Vec<u8>, block: &TFC, _: Option<&Certificate>| {
        let mut block_bytes = Vec::new();
        block.write_without_signatures(&mut block_bytes).expect("writing to a Vec does not fail");
        write_with_length(out, &block_bytes);
    };
    decisions_packet(PACKET_TYPE_BFT_DECISIONS_WITHOUT_SIGNATURES, decisions, write_block, |fat_pointer| {
        fat_pointer.to_bytes_without_signatures().to_vec()
    })
}

/// `bytes` after their u32 LE length, which is far below `u32::MAX`: a TFC is bounded by
/// tenderlink's 1 MiB proposal limit, a fat pointer by its 128 seats.
fn write_with_length(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// `write_block` gets the certificate of the decision before in the message, if there is one.
fn decisions_packet<'a>(
    packet_type: u8,
    decisions: impl IntoIterator<Item = (BftHeight64, &'a TFC, &'a FatPointerToTFC)>,
    write_block: impl Fn(&mut Vec<u8>, &TFC, Option<&Certificate>),
    pointer_bytes: impl Fn(&FatPointerToTFC) -> Vec<u8>,
) -> Vec<u8> {
    let mut out = vec![packet_type, 0, 0];
    let mut n: u16 = 0;
    let mut earlier: Option<&Certificate> = None;
    for (height, block, fat_pointer) in decisions {
        if n == MAX_DECISIONS_PER_MESSAGE {
            break;
        }
        let mut item = Vec::new();
        item.extend_from_slice(&height.0.to_le_bytes());
        write_block(&mut item, block, earlier);
        write_with_length(&mut item, &pointer_bytes(fat_pointer));
        if n > 0 && out.len() + item.len() > DECISIONS_MESSAGE_BUDGET {
            break;
        }
        out.extend_from_slice(&item);
        n += 1;
        earlier = Some(&fat_pointer.certificate);
    }
    out[1..3].copy_from_slice(&n.to_le_bytes());
    out
}

/// `block`'s encoding with nobody signed in its parent's certificate.
fn unsigned_block_bytes(block: &TFC) -> Vec<u8> {
    let unsigned = TFC {
        version: block.version,
        height: block.height,
        previous_block_fat_ptr: block.previous_block_fat_ptr.bft_info().with_certificate(Certificate::EMPTY),
        fat_pointer_history_root: block.fat_pointer_history_root,
        fat_pointer_history_path: block.fat_pointer_history_path.clone(),
        headers: block.headers.clone(),
        slashforks: block.slashforks.clone(),
        do_not_include_until_bc_height: block.do_not_include_until_bc_height,
    };
    unsigned.zcash_serialize_to_vec().expect("a certificate nobody signed serializes")
}

fn signature_at(certificate: &Certificate, position: usize) -> Option<&TaggedSignature> {
    certificate.iter().find(|(signer, _)| *signer == position).map(|(_, signature)| signature)
}

/// Writes `certificate` for a reader that holds `earlier`, the certificate of the decision before:
/// a signer bitmap of the positions whose signature is the one `earlier` has there, then the
/// certificate of the other signers. The first decision of a message has no `earlier`.
fn write_parent_certificate(out: &mut Vec<u8>, certificate: &Certificate, earlier: Option<&Certificate>) {
    assert!(certificate.holds_signatures(), "the caller's certificates have their signatures");
    let mut repeated = [0u8; SIGNER_BITMAP_LEN];
    let mut others = Vec::new();
    for (position, signature) in certificate.iter() {
        if earlier.and_then(|earlier| signature_at(earlier, position)) == Some(signature) {
            repeated[position / 8] |= 1 << (position % 8);
        } else {
            others.push((position, signature.clone()));
        }
    }
    out.extend_from_slice(&repeated);
    let others = Certificate::from_signers(others).expect("a certificate's own positions, in order");
    out.extend_from_slice(&others.to_bytes());
}

/// Reads what [`write_parent_certificate`] wrote. `None` for a repeated position that `earlier`
/// has no signature at, and for a signature written out that `earlier` has.
fn read_parent_certificate(r: &mut Reader, earlier: Option<&Certificate>) -> Option<Certificate> {
    let repeated = r.take(SIGNER_BITMAP_LEN)?;
    let others = Certificate::read(&mut r.0).ok()?;
    let mut signed = Vec::new();
    for position in 0..CERTIFICATE_SEATS {
        let held = earlier.and_then(|earlier| signature_at(earlier, position));
        let written = signature_at(&others, position);
        let signature = if repeated[position / 8] >> (position % 8) & 1 == 1 {
            if written.is_some() {
                return None;
            }
            held?
        } else {
            let Some(written) = written else { continue };
            if held == Some(written) {
                return None;
            }
            written
        };
        signed.push((position, signature.clone()));
    }
    Certificate::from_signers(signed)
}

/// The block in `bytes` ([`unsigned_block_bytes`]) with its parent's `certificate` put back, if it
/// is one [`TFC::from_canonical_bytes`] takes and tenderlink could have decided.
fn signed_block(bytes: &[u8], certificate: Certificate) -> Option<TFC> {
    let mut block = TFC::zcash_deserialize(bytes).ok()?;
    if !block.previous_block_fat_ptr.certificate.is_empty() || block.zcash_serialize_to_vec().ok()? != bytes {
        return None;
    }
    // Tenderlink decides nothing larger, so a larger block is not a decision.
    if bytes.len() - SIGNER_BITMAP_LEN + certificate.serialized_size() > tenderlink::PROPOSAL_MAX_SIZE {
        return None;
    }
    block.previous_block_fat_ptr.certificate = certificate;
    block.history_root_holds_parent_pointer().then_some(block)
}

/// The next block's bytes, after their length.
fn take_block<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    let block_len = r.u32()? as usize;
    // Tenderlink decides nothing larger, so a larger block is not a decision.
    if block_len > tenderlink::PROPOSAL_MAX_SIZE {
        return None;
    }
    r.take(block_len)
}

/// A cursor over a received message body (after the type byte). Every read is bounds-checked.
pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(head)
    }
    pub(super) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    pub(super) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    pub(super) fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// `body` is the message after its type byte. `None` when malformed or carrying trailing bytes.
pub fn read_bft_status(body: &[u8]) -> Option<u64> {
    let mut r = Reader(body);
    let decided_len = r.u64()?;
    r.0.is_empty().then_some(decided_len)
}

/// `(from, count)`, with `count` capped at [`MAX_DECISIONS_PER_MESSAGE`].
pub fn read_bft_req(body: &[u8]) -> Option<(u64, u16)> {
    let mut r = Reader(body);
    let from = r.u64()?;
    let count = r.u16()?;
    r.0.is_empty().then_some((from, count.min(MAX_DECISIONS_PER_MESSAGE)))
}

/// Assumption, established at ingest: every TFC a peer gives us has at least one header.
/// `read_decisions` refuses one with none, and nothing else turns peer bytes into a block.
/// Code that relies on it (a block's snapshot is `headers[0]`'s parent) names this, so removing
/// the check here means revisiting every such site.
pub(crate) const ASSUME_TFC_HAS_HEADERS: () = ();

/// The decisions in a `BFT_DECISIONS` body, which must be consecutive heights. Blocks must be
/// canonically encoded and commit to the parent certificate they carry, as validation requires of
/// proposals (`tfc_from_canonical_bytes`): a decision is remembered by its hash, which leaves that
/// certificate out.
pub fn read_bft_decisions(body: &[u8]) -> Option<Vec<WireDecision>> {
    let read_block = |r: &mut Reader, earlier: Option<&Certificate>| {
        let bytes = take_block(r)?;
        signed_block(bytes, read_parent_certificate(r, earlier)?)
    };
    read_decisions(body, read_block, FatPointerToTFC::try_from_bytes)
}

/// [`read_bft_decisions`] for a `BFT_DECISIONS_WITHOUT_SIGNATURES` body. Every certificate somebody
/// signed comes out without its signatures.
pub fn read_bft_decisions_without_signatures(body: &[u8]) -> Option<Vec<WireDecision>> {
    let read_block = |r: &mut Reader, _: Option<&Certificate>| TFC::from_canonical_bytes_without_signatures(take_block(r)?);
    read_decisions(body, read_block, |bytes| {
        FatPointerToTFC::from_bytes_without_signatures(bytes.try_into().ok()?)
    })
}

fn read_decisions(
    body: &[u8],
    read_block: impl Fn(&mut Reader, Option<&Certificate>) -> Option<TFC>,
    read_pointer: impl Fn(&[u8]) -> Option<FatPointerToTFC>,
) -> Option<Vec<WireDecision>> {
    let mut r = Reader(body);
    let n = r.u16()?;
    if n > MAX_DECISIONS_PER_MESSAGE {
        return None;
    }
    let mut decisions: Vec<WireDecision> = Vec::with_capacity(n.into());
    for _ in 0..n {
        let height = BftHeight64(r.u64()?);
        let block = read_block(&mut r, decisions.last().map(|earlier| &earlier.fat_pointer.certificate))?;
        // ASSUME_TFC_HAS_HEADERS: a block's snapshot is its first header's parent, so a
        // block with none is no block.
        if block.headers.is_empty() {
            return None;
        }
        let fp_len = r.u32()? as usize;
        let fat_pointer = read_pointer(r.take(fp_len)?)?;
        if let Some(prev) = decisions.last().map(|d| d.height) {
            // Both heights are the peer's: nothing follows u64::MAX.
            if prev.checked_next() != Some(height) {
                return None;
            }
        }
        decisions.push(WireDecision { height, block, fat_pointer });
    }
    r.0.is_empty().then_some(decisions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::bft::with_parent_certificate;
    use zcash_primitives::bft::{BftHeight, BlockHeight64};
    use zcash_primitives::block::{BlockHash, BlockHeaderData as BcBlockHeader};

    fn decision(height: u64) -> WireDecision {
        let header = BcBlockHeader {
            version: 4,
            prev_block: BlockHash([1; 32]),
            merkle_root: [2; 32],
            final_sapling_root: [3; 32],
            time: 4,
            bits: 5,
            nonce: [6; 32],
            solution: vec![7; 1344],
        };
        let block = with_parent_certificate(TFC {
            version: 0,
            // Heights fit u32 in these tests.
            height: BftHeight(height as u32),
            previous_block_fat_ptr: FatPointerToTFC::null(),
            fat_pointer_history_root: [0; 32],
            fat_pointer_history_path: Vec::new(),
            headers: vec![header; 4],
            slashforks: Vec::new(),
            do_not_include_until_bc_height: BlockHeight64(0),
        });
        WireDecision { height: BftHeight64(height), block, fat_pointer: FatPointerToTFC::null() }
    }

    fn encode(decisions: &[WireDecision]) -> Vec<u8> {
        bft_decisions_packet(decisions.iter().map(|d| (d.height, &d.block, &d.fat_pointer)))
    }

    #[test]
    fn bft_sync_messages_round_trip() {
        let status = bft_status_packet(12_345);
        assert_eq!(status[0], PACKET_TYPE_BFT_STATUS);
        assert_eq!(read_bft_status(&status[1..]), Some(12_345));

        let req = bft_req_packet(70, 500);
        assert_eq!(req[0], PACKET_TYPE_BFT_REQ);
        assert_eq!(read_bft_req(&req[1..]), Some((70, MAX_DECISIONS_PER_MESSAGE)));

        let decisions = vec![decision(5), decision(6), decision(7)];
        let packet = encode(&decisions);
        assert_eq!(packet[0], PACKET_TYPE_BFT_DECISIONS);
        assert_eq!(read_bft_decisions(&packet[1..]), Some(decisions));
    }

    /// Check the signed 0x42 framing and parent-certificate compression against
    /// bytes assembled from the ZIP field order. TFC and fat-pointer encoding
    /// remain opaque payloads here. Synthetic signatures exercise byte identity,
    /// position order and reuse without asserting certificate validity.
    #[test]
    fn compressed_parent_certificates_match_the_decided_chain_wire_fields() {
        let mut first = decision(5);
        first.fat_pointer = FatPointerToTFC::from_parts(
            (&first.block).into(),
            first.height,
            2,
            Certificate::from_signers([
                (0, TaggedSignature::ed25519([0x11; 64])),
                (127, TaggedSignature::ed25519([0x22; 64])),
            ])
            .unwrap(),
        );
        let mut second = decision(6);
        second.block.previous_block_fat_ptr = first.fat_pointer.bft_info().with_certificate(
            Certificate::from_signers([
                (0, TaggedSignature::ed25519([0x11; 64])),
                (8, TaggedSignature::ed25519([0x33; 64])),
                (127, TaggedSignature::ed25519([0x44; 64])),
            ])
            .unwrap(),
        );
        second.block = with_parent_certificate(second.block);

        // Use serialization only for the two opaque payload types. The count,
        // heights, lengths, reuse bitmap and remaining signatures are written
        // here independently of the decision packet and compression helpers.
        let payloads = [&first, &second].map(|decision| {
            let mut block = decision.block.clone();
            block.previous_block_fat_ptr.certificate = Certificate::EMPTY;
            (
                block.zcash_serialize_to_vec().unwrap(),
                decision.fat_pointer.to_bytes(),
            )
        });
        let mut expected = vec![0x42, 2, 0];
        expected.extend_from_slice(&5u64.to_le_bytes());
        expected.extend_from_slice(&(payloads[0].0.len() as u32).to_le_bytes());
        expected.extend_from_slice(&payloads[0].0);
        let first_repeated = expected.len();
        expected.extend_from_slice(&[0; 16]);
        let mut first_others = [0; 16];
        first_others[0] = 1;
        expected.extend_from_slice(&first_others);
        expected.push(1); // Ed25519 signature tag.
        expected.extend_from_slice(&[3; 64]);
        expected.extend_from_slice(&(payloads[0].1.len() as u32).to_le_bytes());
        expected.extend_from_slice(&payloads[0].1);

        expected.extend_from_slice(&6u64.to_le_bytes());
        expected.extend_from_slice(&(payloads[1].0.len() as u32).to_le_bytes());
        expected.extend_from_slice(&payloads[1].0);
        let second_repeated = expected.len();
        let mut repeated = [0; 16];
        repeated[0] = 1; // Only seat 0 repeats its exact earlier signature.
        expected.extend_from_slice(&repeated);
        let second_others = expected.len();
        let mut others = [0; 16];
        others[1] = 1; // Seat 8 is new.
        others[15] = 0x80; // Seat 127 changes its signature.
        expected.extend_from_slice(&others);
        expected.push(1);
        expected.extend_from_slice(&[0x33; 64]);
        expected.push(1);
        expected.extend_from_slice(&[0x44; 64]);
        let second_parent_end = expected.len();
        expected.extend_from_slice(&(payloads[1].1.len() as u32).to_le_bytes());
        expected.extend_from_slice(&payloads[1].1);

        let decisions = vec![first, second];
        assert_eq!(encode(&decisions), expected);
        assert_eq!(read_bft_decisions(&expected[1..]), Some(decisions));

        let mut invalid_first_repeat = expected.clone();
        invalid_first_repeat[first_repeated + 1] = 1;
        assert_eq!(read_bft_decisions(&invalid_first_repeat[1..]), None);
        let mut absent_earlier_signer = expected.clone();
        absent_earlier_signer[second_repeated] |= 2;
        assert_eq!(read_bft_decisions(&absent_earlier_signer[1..]), None);

        // Spell seat 0 out as well as reusing it, then spell it out with reuse
        // cleared. Both encodings violate the canonical compression rule.
        let mut explicit_repeat = others.to_vec();
        explicit_repeat[0] = 1;
        explicit_repeat.push(1);
        explicit_repeat.extend_from_slice(&[0x11; 64]);
        explicit_repeat.push(1);
        explicit_repeat.extend_from_slice(&[0x33; 64]);
        explicit_repeat.push(1);
        explicit_repeat.extend_from_slice(&[0x44; 64]);
        for reuse in [true, false] {
            let mut duplicate = expected[..second_others].to_vec();
            duplicate[second_repeated] = u8::from(reuse);
            duplicate.extend_from_slice(&explicit_repeat);
            duplicate.extend_from_slice(&expected[second_parent_end..]);
            assert_eq!(read_bft_decisions(&duplicate[1..]), None);
        }
    }

    #[test]
    fn malformed_bft_sync_messages_are_refused() {
        let decisions = vec![decision(5), decision(6)];
        let packet = encode(&decisions);

        // Truncated anywhere, or with a trailing byte.
        for cut in 1..packet.len() - 1 {
            assert_eq!(read_bft_decisions(&packet[1..cut]), None, "cut at {cut}");
        }
        let mut trailing = packet.clone();
        trailing.push(0);
        assert_eq!(read_bft_decisions(&trailing[1..]), None);
        // Even a zero-count trailer from the old decision format is extra data.
        trailing.push(0);
        assert_eq!(read_bft_decisions(&trailing[1..]), None);

        // Heights that do not follow on from each other.
        let gap = encode(&[decision(5), decision(7)]);
        assert_eq!(read_bft_decisions(&gap[1..]), None);

        // A block with no headers has no snapshot (asking for it panics). It encodes canonically,
        // so only the explicit check refuses it.
        let mut headerless = decision(5);
        headerless.block.headers.clear();
        let headerless = encode(&[headerless]);
        assert_eq!(read_bft_decisions(&headerless[1..]), None);

        // A count beyond the cap, before anything is allocated for it.
        let mut too_many = vec![0u8; 2];
        too_many[..2].copy_from_slice(&(MAX_DECISIONS_PER_MESSAGE + 1).to_le_bytes());
        assert_eq!(read_bft_decisions(&too_many), None);

        assert_eq!(read_bft_status(&[1, 2, 3]), None);
        assert_eq!(read_bft_req(&[0; 11]), None);
    }

    #[test]
    fn a_block_larger_than_any_proposal_is_refused_before_decoding() {
        // A well-formed block, canonically encoded, that only the size cap refuses.
        let mut big = decision(5);
        big.block.headers = vec![big.block.headers[0].clone(); 1000];
        assert!(big.block.zcash_serialize_to_vec().unwrap().len() > tenderlink::PROPOSAL_MAX_SIZE);
        assert_eq!(read_bft_decisions(&encode(&[big])[1..]), None);
    }

    #[test]
    fn a_decisions_message_stays_within_its_budget() {
        let big: Vec<WireDecision> = (0..MAX_DECISIONS_PER_MESSAGE as u64 + 10).map(|h| decision(h)).collect();
        let packet = encode(&big);
        let read = read_bft_decisions(&packet[1..]).unwrap();
        assert!(read.len() <= MAX_DECISIONS_PER_MESSAGE as usize);
        assert!(packet.len() <= DECISIONS_MESSAGE_BUDGET);
        assert_eq!(read[0].height, BftHeight64(0));
    }

    #[test]
    fn a_decision_after_the_last_u64_height_is_refused_not_a_panic() {
        // Heights are the peer's. Checked as `prev + 1`, this overflowed: in a debug build
        // (overflow checks on, panic = "abort") one message took the node down, and with
        // wrapping arithmetic height 0 followed on from u64::MAX.
        let wrapped = encode(&[decision(u64::MAX), decision(0)]);
        assert_eq!(read_bft_decisions(&wrapped[1..]), None);
        let repeated = encode(&[decision(u64::MAX), decision(u64::MAX)]);
        assert_eq!(read_bft_decisions(&repeated[1..]), None);
        // Alone, the last height is a well-formed decision; what it means is the caller's to judge.
        let last = vec![decision(u64::MAX)];
        assert_eq!(read_bft_decisions(&encode(&last)[1..]), Some(last));
    }

    // ---- property tests: these parsers run at ingest, on whatever bytes a peer sends ----

    use proptest::prelude::*;
    use proptest::sample::Index;
    use zcash_primitives::bft::{PubKeyID, SlashForkConfig};

    fn bytes<const N: usize>() -> impl Strategy<Value = [u8; N]> {
        proptest::collection::vec(any::<u8>(), N).prop_map(|v| v.try_into().expect("N bytes"))
    }

    fn any_fat_pointer() -> impl Strategy<Value = FatPointerToTFC> {
        zebra_chain::block::arbitrary::any_fat_pointer()
    }

    fn any_header() -> impl Strategy<Value = BcBlockHeader> {
        let solution = prop_oneof![proptest::collection::vec(any::<u8>(), 0..40), Just(vec![7; 1344])];
        (any::<i32>(), bytes::<32>(), bytes::<32>(), bytes::<32>(), any::<u32>(), any::<u32>(), bytes::<32>(), solution).prop_map(
            |(version, prev_block, merkle_root, final_sapling_root, time, bits, nonce, solution)| BcBlockHeader {
                version,
                prev_block: BlockHash(prev_block),
                merkle_root,
                final_sapling_root,
                time,
                bits,
                nonce,
                solution,
            },
        )
    }

    fn any_slashfork() -> impl Strategy<Value = SlashForkConfig> {
        (any::<u64>(), any::<u64>(), proptest::collection::vec(bytes::<32>().prop_map(PubKeyID), 0..3))
            .prop_map(|(pow_activation_height, bft_certificate_height, terminated_finalizers)| SlashForkConfig { pow_activation_height: BlockHeight64(pow_activation_height), bft_certificate_height: BftHeight64(bft_certificate_height), terminated_finalizers })
    }

    /// A block with 1..`max_headers` headers.
    fn any_block(max_headers: usize) -> impl Strategy<Value = TFC> {
        (any::<u32>(), any_fat_pointer(), proptest::collection::vec(any_header(), 1..max_headers),
         proptest::collection::vec(any_slashfork(), 0..3), any::<u64>(), proptest::collection::vec(bytes::<32>(), 32)).prop_map(
            |(height, previous_block_fat_ptr, headers, slashforks, bound, fat_pointer_history_path)| with_parent_certificate(TFC {
                version: 0,
                height: BftHeight(height),
                previous_block_fat_ptr,
                fat_pointer_history_root: [0; 32],
                fat_pointer_history_path,
                headers,
                slashforks,
                do_not_include_until_bc_height: BlockHeight64(bound),
            }),
        )
    }

    /// `n` decisions in `1..max_n`, at consecutive heights from anywhere in u64 that leaves room
    /// for them.
    /// A block's parent certificate takes some signatures of the decision before it, and has
    /// others at the same positions.
    fn any_decisions(max_n: usize, max_headers: usize) -> impl Strategy<Value = Vec<WireDecision>> {
        let decision = (any_block(max_headers), any_fat_pointer(), any::<[u8; SIGNER_BITMAP_LEN]>(), any::<[u8; SIGNER_BITMAP_LEN]>());
        proptest::collection::vec(decision, 1..max_n).prop_flat_map(|decisions| {
            let n = decisions.len() as u64;
            let from = prop_oneof![Just(0), Just(u64::MAX - (n - 1)), 0..=u64::MAX - (n - 1)];
            (Just(decisions), from)
        }).prop_map(|(decisions, from)| {
            let mut out: Vec<WireDecision> = Vec::new();
            for (i, (mut block, fat_pointer, taken, changed)) in decisions.into_iter().enumerate() {
                if let Some(earlier) = out.last() {
                    let parent = &mut block.previous_block_fat_ptr.certificate;
                    let mut signed: std::collections::BTreeMap<_, _> = parent.iter().map(|(position, signature)| (position, signature.clone())).collect();
                    for (position, signature) in earlier.fat_pointer.certificate.iter() {
                        let bit = |bits: &[u8; SIGNER_BITMAP_LEN]| bits[position / 8] >> (position % 8) & 1 == 1;
                        if bit(&taken) {
                            signed.insert(position, signature.clone());
                        } else if bit(&changed) {
                            let mut other: [u8; 64] = signature.as_bytes()[1..].try_into().unwrap();
                            other[position % 64] ^= 1;
                            signed.insert(position, TaggedSignature::ed25519(other));
                        }
                    }
                    *parent = Certificate::from_signers(signed).unwrap();
                    block = with_parent_certificate(block);
                }
                out.push(WireDecision { height: BftHeight64(from + i as u64), block, fat_pointer });
            }
            out
        })
    }

    /// One change to a well-formed body, as in tx_relay's tests.
    #[derive(Debug, Clone)]
    enum Mutation {
        Truncate(Index),
        Append(Vec<u8>),
        FlipBit(Index, u8),
        SetCount(u16),
    }

    fn any_mutation() -> impl Strategy<Value = Mutation> {
        prop_oneof![
            any::<Index>().prop_map(Mutation::Truncate),
            proptest::collection::vec(any::<u8>(), 1..70).prop_map(Mutation::Append),
            (any::<Index>(), 0..8u8).prop_map(|(at, bit)| Mutation::FlipBit(at, bit)),
            any::<u16>().prop_map(Mutation::SetCount),
        ]
    }

    /// `body` (with its u16 count first) mutated, and whether a reader must refuse it: a cut, an
    /// extra byte, or a count other than what follows always leaves it malformed.
    fn mutated(body: &[u8], mutation: &Mutation) -> (Vec<u8>, bool) {
        let mut out = body.to_vec();
        match mutation {
            Mutation::Truncate(at) => {
                out.truncate(at.index(body.len()));
                (out, true)
            }
            Mutation::Append(bytes) => {
                out.extend_from_slice(bytes);
                (out, true)
            }
            Mutation::FlipBit(at, bit) => {
                out[at.index(body.len())] ^= 1 << bit;
                (out, false)
            }
            Mutation::SetCount(count) => {
                let refused = out[..2] != count.to_le_bytes();
                out[..2].copy_from_slice(&count.to_le_bytes());
                (out, refused)
            }
        }
    }

    /// A count from the edges of its range, then anything.
    fn any_body() -> impl Strategy<Value = Vec<u8>> {
        let count = prop_oneof![Just(0u16), Just(1), Just(2), Just(MAX_DECISIONS_PER_MESSAGE), Just(MAX_DECISIONS_PER_MESSAGE + 1), Just(u16::MAX), any::<u16>()];
        let shaped = (count, proptest::collection::vec(any::<u8>(), 0..4096)).prop_map(|(count, rest)| {
            let mut body = count.to_le_bytes().to_vec();
            body.extend(rest);
            body
        });
        prop_oneof![proptest::collection::vec(any::<u8>(), 0..32), proptest::collection::vec(any::<u8>(), 0..4096), shaped]
    }

    #[test]
    fn a_count_alone_never_allocates_more_than_its_cap_allows() {
        // The count is checked against the cap before `Vec::with_capacity(count)`.
        assert!(usize::from(MAX_DECISIONS_PER_MESSAGE) * std::mem::size_of::<WireDecision>() <= 32 << 10);
        for count in [MAX_DECISIONS_PER_MESSAGE + 1, u16::MAX] {
            assert_eq!(read_bft_decisions(&count.to_le_bytes()), None);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]

        #[test]
        fn a_bft_status_reads_from_exactly_eight_bytes(body in proptest::collection::vec(any::<u8>(), 0..20)) {
            let expected = <[u8; 8]>::try_from(&body[..]).ok().map(u64::from_le_bytes);
            prop_assert_eq!(read_bft_status(&body), expected);
        }

        #[test]
        fn a_bft_status_round_trips(decided_len: u64) {
            let packet = bft_status_packet(decided_len);
            prop_assert_eq!(packet[0], PACKET_TYPE_BFT_STATUS);
            prop_assert_eq!(read_bft_status(&packet[1..]), Some(decided_len));
        }

        #[test]
        fn a_bft_req_reads_from_exactly_ten_bytes_with_its_count_capped(body in proptest::collection::vec(any::<u8>(), 0..24)) {
            let expected = (body.len() == 10).then(|| {
                let count = u16::from_le_bytes([body[8], body[9]]);
                (u64::from_le_bytes(body[..8].try_into().unwrap()), count.min(MAX_DECISIONS_PER_MESSAGE))
            });
            prop_assert_eq!(read_bft_req(&body), expected);
        }

        #[test]
        fn a_bft_req_round_trips_with_its_count_capped(from: u64, count: u16) {
            let packet = bft_req_packet(from, count);
            prop_assert_eq!(packet[0], PACKET_TYPE_BFT_REQ);
            prop_assert_eq!(read_bft_req(&packet[1..]), Some((from, count.min(MAX_DECISIONS_PER_MESSAGE))));
        }

        #[test]
        fn arbitrary_bytes_never_read_as_decisions_that_are_not_exactly_them(body in any_body()) {
            if let Some(decisions) = read_bft_decisions(&body) {
                prop_assert!(decisions.len() <= usize::from(MAX_DECISIONS_PER_MESSAGE));
                prop_assert_eq!(&encode(&decisions)[1..], &body[..]);
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn decisions_round_trip_at_any_heights(decisions in any_decisions(6, 5)) {
            let packet = encode(&decisions);
            prop_assert_eq!(packet[0], PACKET_TYPE_BFT_DECISIONS);
            // The parent pointer and decision certificate must both round-trip exactly.
            prop_assert_eq!(read_bft_decisions(&packet[1..]), Some(decisions));
        }

        #[test]
        fn decisions_at_heights_that_do_not_follow_on_are_refused(decisions in any_decisions(4, 3), heights in proptest::collection::vec(prop_oneof![Just(0), Just(u64::MAX), any::<u64>()], 4)) {
            let mut decisions = decisions;
            for (decision, height) in decisions.iter_mut().zip(heights) {
                decision.height = BftHeight64(height);
            }
            let consecutive = decisions.windows(2).all(|w| w[0].height.checked_next() == Some(w[1].height));
            let read = read_bft_decisions(&encode(&decisions)[1..]);
            prop_assert_eq!(read.is_some(), consecutive);
        }

        #[test]
        fn a_mutated_decisions_message_is_refused_or_reads_as_exactly_what_it_says(decisions in any_decisions(4, 3), mutation in any_mutation()) {
            let packet = encode(&decisions);
            let (body, refused) = mutated(&packet[1..], &mutation);
            if let Some(read) = read_bft_decisions(&body) {
                prop_assert!(!refused, "{mutation:?} read as {} decisions", read.len());
                prop_assert!(read.iter().all(|d| !d.block.headers.is_empty()));
                prop_assert_eq!(&encode(&read)[1..], &body[..]);
            }
        }
    }

    proptest! {
        // Each case encodes up to a few MB of decisions.
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn a_decisions_message_passes_its_budget_only_to_carry_one_large_decision(count in 1..=MAX_DECISIONS_PER_MESSAGE as usize + 8, headers in prop_oneof![1..8usize, 1..720usize]) {
            // Large blocks, made by repeating real-sized headers, up to past the largest proposal.
            let mut template = decision(0);
            template.block.headers = vec![template.block.headers[0].clone(); headers];
            let block_len = template.block.zcash_serialize_to_vec().unwrap().len();
            let decisions: Vec<WireDecision> = (0..count as u64).map(|height| WireDecision { height: BftHeight64(height), ..template.clone() }).collect();
            let packet = encode(&decisions);
            let read = read_bft_decisions(&packet[1..]);
            if block_len > tenderlink::PROPOSAL_MAX_SIZE {
                // Not a decision: the builder is never given one (tenderlink decides nothing
                // larger), and the reader refuses it.
                prop_assert_eq!(read, None);
                return Ok(());
            }
            let read = read.unwrap();
            prop_assert!(!read.is_empty() && read.len() <= usize::from(MAX_DECISIONS_PER_MESSAGE));
            prop_assert!(read.len() == 1 || packet.len() <= DECISIONS_MESSAGE_BUDGET, "{} decisions in {} bytes", read.len(), packet.len());
            prop_assert_eq!(&read[..], &decisions[..read.len()]);
            // Full: the next would not have fit, or the count is at its cap.
            if read.len() < decisions.len() && read.len() < usize::from(MAX_DECISIONS_PER_MESSAGE) {
                let next_len = encode(&decisions[read.len()..read.len() + 1]).len() - 3;
                prop_assert!(packet.len() + next_len > DECISIONS_MESSAGE_BUDGET);
            }
        }
    }
}
