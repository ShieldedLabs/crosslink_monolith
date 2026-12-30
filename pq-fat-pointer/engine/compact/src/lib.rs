//! Portable v5 verifier. No allocations, FFI or hidden I/O in this driver.
//! Call verify_for with independently supplied chain data. Kernel provides
//! the transcript reader and equation checker. This crate computes the roster root.

#![no_std]
#![forbid(unsafe_code)]

/// Bytes of a roster row: a key of 24, a stake of 8 and a name of 32.
pub const ROW: usize = 64;
/// Bytes of the hint for one signer.
pub const HINT: usize = 144;

fn u16_at(bytes: &[u8], offset: usize) -> usize {
    bytes[offset] as usize + 256 * bytes[offset + 1] as usize
}

fn u32_at(bytes: &[u8], offset: usize) -> usize {
    u16_at(bytes, offset) + 65_536 * u16_at(bytes, offset + 2)
}

fn stake(proof: &[u8], i: usize) -> u128 {
    let offset = ROW * i + 24;
    u32_at(proof, offset) as u128 + 4_294_967_296 * u32_at(proof, offset + 4) as u128
}

fn nonzero_height(statement: &[u8]) -> bool {
    let mut j = 0;
    while j < 8 {
        if statement[64 + j] != 0 {
            return true;
        }
        j += 1;
    }
    false
}

fn selected(statement: &[u8], i: usize) -> bool {
    (statement[78 + i / 8] >> (i % 8)) & 1 == 1
}

fn clean_tail(statement: &[u8], mut i: usize) -> bool {
    while i < 1024 {
        if selected(statement, i) {
            return false;
        }
        i += 1;
    }
    true
}

// The finalizer's name follows the key and the stake. Only the name has to
// be unique. Two finalizers with one key still sign different messages.
fn same_finalizer(proof: &[u8], i: usize, j: usize) -> bool {
    let mut k = 32;
    while k < ROW {
        if proof[ROW * i + k] != proof[ROW * j + k] {
            return false;
        }
        k += 1;
    }
    true
}

fn fresh_finalizer(proof: &[u8], i: usize) -> bool {
    let mut j = 0;
    while j < i {
        if same_finalizer(proof, i, j) {
            return false;
        }
        j += 1;
    }
    true
}

fn valid_rows(proof: &[u8], n: usize) -> bool {
    let mut i = 0;
    while i < n {
        if stake(proof, i) == 0 || !fresh_finalizer(proof, i) {
            return false;
        }
        i += 1;
    }
    true
}

fn tally(statement: &[u8], proof: &[u8], n: usize) -> (u128, u128, usize) {
    let mut total = 0;
    let mut signed = 0;
    let mut count = 0;
    let mut i = 0;
    while i < n {
        let weight = stake(proof, i);
        total += weight;
        if selected(statement, i) {
            signed += weight;
            count += 1;
        }
        i += 1;
    }
    (total, signed, count)
}

/// Return zero on rejection. On success return the byte offset immediately
/// after the roster and one 144-byte hint slot per selected position.
/// The caller still has to authenticate that data and check the proof body.
pub fn prefix_len(statement: &[u8], proof: &[u8]) -> usize {
    if statement.len() != 238 || proof.len() > 1_048_576 {
        return 0;
    }
    if !nonzero_height(statement) || statement[75] < 128 {
        return 0;
    }
    let n = u16_at(statement, 76);
    if n == 0 || n > 1024 || proof.len() < ROW * n {
        return 0;
    }
    if !clean_tail(statement, n) || !valid_rows(proof, n) {
        return 0;
    }
    let (total, signed, count) = tally(statement, proof, n);
    if 3 * signed <= 2 * total {
        return 0;
    }
    let used = ROW * n + HINT * count;
    if used > proof.len() {
        return 0;
    }
    used
}

/// The borrowed roster bytes, the reserved hints and the untouched proof body.
/// Admission authorises no vote. The caller still needs all three slices.
pub type Admitted<'a> = (&'a [u8], &'a [u8], &'a [u8]);

/// Return three adjacent subslices on success. Reject without producing a
/// partial result. No allocation or copy of the proof is needed.
pub fn admit<'p>(statement: &[u8], proof: &'p [u8]) -> Option<Admitted<'p>> {
    let used = prefix_len(statement, proof);
    if used == 0 {
        return None;
    }
    let (prefix, body) = proof.split_at(used);
    let (roster, hints) = prefix.split_at(ROW * u16_at(statement, 76));
    Some((roster, hints, body))
}

fn supported(version: usize, profile: usize, parameters: &[u8]) -> bool {
    version == 5 && profile == 1 && parameters.len() == 4 && u32_at(parameters, 0) == 257
}

/// Check the two lengths before inspecting either input.
fn dimensions(statement_len: usize, proof_len: usize) -> bool {
    statement_len == 238 && proof_len <= 1_048_576 && proof_len >= 12
}

/// Check the eight marker bytes and the exact little-endian payload length.
fn payload(proof: &[u8]) -> Option<&[u8]> {
    if proof.len() < 12
        || u32_at(proof, 0) != 0x0550_4643
        || u32_at(proof, 4) != 257
        || u32_at(proof, 8) != proof.len() - 12
    {
        return None;
    }
    let (_, data) = proof.split_at(12);
    Some(data)
}

/// Compare the entire commitment field at the end of the public statement.
fn matches_root(statement: &[u8], root: &[u8; 32]) -> bool {
    let mut i = 0;
    while i < 32 {
        if statement[206 + i] != root[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// All cryptographic work has the same public inputs as the decision.
/// The transcript reader must authenticate openings and consume both ends.
/// The equation checker must exhaust the resulting event stream.
pub trait Kernel {
    type Tape;

    fn read(count: usize, seed: [u8; 32], tail: &[u8]) -> Option<Self::Tape>;
    fn equations(statement: &[u8], rows: &[u8], hints: &[u8], events: Self::Tape) -> bool;
}

/// Verify only the supplied statement. Use verify_for to check an expected
/// context. All borrowed parts originate from the same proof.
pub fn verify<K: Kernel>(
    version: usize,
    profile: usize,
    parameters: &[u8],
    statement: &[u8],
    proof: &[u8],
) -> bool {
    if !dimensions(statement.len(), proof.len()) || !supported(version, profile, parameters) {
        return false;
    }
    let Some(data) = payload(proof) else {
        return false;
    };
    let Some((rows, hints, tail)) = admit(statement, data) else {
        return false;
    };
    if !matches_root(statement, &standard_root(rows)) {
        return false;
    }
    let Some(seed) = statement_hash(statement, rows, hints) else {
        return false;
    };
    let Some(events) = K::read(hints.len() / HINT, seed, tail) else {
        return false;
    };
    K::equations(statement, rows, hints, events)
}

fn match_range(expected: &[u8], statement: &[u8], mut i: usize, stop: usize) -> bool {
    while i < stop {
        if expected[i] != statement[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Both arguments must have the 238-byte public layout. Compare all fields
/// supplied by the chain. If the chain does not specify a signer set, ignore
/// just the 128 bytes reserved for it in the expected context.
pub fn matches_expected(expected: &[u8], pin: bool, statement: &[u8]) -> bool {
    if expected.len() != 238 || statement.len() != 238 {
        return false;
    }
    if pin {
        return match_range(expected, statement, 0, 238);
    }
    match_range(expected, statement, 0, 78) && match_range(expected, statement, 206, 238)
}

/// The trusted caller supplies the expected vote, roster and bitmap policy.
/// A successful comparison by itself never authorizes a vote.
pub fn verify_for<K: Kernel>(
    version: usize,
    profile: usize,
    parameters: &[u8],
    expected: &[u8],
    pin: bool,
    statement: &[u8],
    proof: &[u8],
) -> bool {
    dimensions(statement.len(), proof.len())
        && matches_expected(expected, pin, statement)
        && verify::<K>(version, profile, parameters, statement, proof)
}

/// Complete two-child relation evaluated by a relay that has both proofs.
/// This is the executable specification for the circuit witness. The parent
/// recipient must never need to call this function or receive these proofs.
pub fn check_children<K: Kernel>(
    version: usize,
    profile: usize,
    parameters: &[u8],
    first_statement: &[u8],
    first_child: &[u8],
    second_statement: &[u8],
    second_child: &[u8],
) -> bool {
    verify::<K>(version, profile, parameters, first_statement, first_child)
        && verify::<K>(version, profile, parameters, second_statement, second_child)
}

/// Experimental full-recursion envelope. The expected profile is supplied
/// independently at the recipient. It binds exactly two ordered v5 statements.
pub const FULL_PROFILE: [u8; 12] = *b"CLBFULL6\x05\x01\x01\x02";
pub const FULL_LIMIT: usize = 1_048_576;

/// The body verifier receives no child packets, reductions, or raw witnesses.
/// It must check both statements, bind their order under FULL_PROFILE and
/// consume the complete parent transcript.
pub trait ParentKernel {
    fn verify(first: &[u8], second: &[u8], body: &[u8]) -> bool;
}

fn parent_payload<'p>(expected_profile: &[u8], packet: &'p [u8]) -> Option<&'p [u8]> {
    if expected_profile.len() != 12
        || packet.len() <= 12
        || packet.len() > FULL_LIMIT
        || !match_range(expected_profile, &FULL_PROFILE, 0, 12)
        || !match_range(expected_profile, packet, 0, 12)
    {
        return None;
    }
    let (_, body) = packet.split_at(12);
    Some(body)
}

pub fn verify_parent<K: ParentKernel>(
    profile: &[u8],
    first: &[u8],
    second: &[u8],
    packet: &[u8],
) -> bool {
    if first.len() != 238 || second.len() != 238 {
        return false;
    }
    let Some(body) = parent_payload(profile, packet) else {
        return false;
    };
    K::verify(first, second, body)
}

/// The two expected contexts and their signer policies are independent.
#[allow(clippy::too_many_arguments)]
pub fn verify_parent_for<K: ParentKernel>(
    profile: &[u8],
    expected_first: &[u8],
    pin_first: bool,
    expected_second: &[u8],
    pin_second: bool,
    first: &[u8],
    second: &[u8],
    packet: &[u8],
) -> bool {
    matches_expected(expected_first, pin_first, first)
        && matches_expected(expected_second, pin_second, second)
        && verify_parent::<K>(profile, first, second, packet)
}

/// Roster operations. The leaf receives exactly one complete 64-byte row.
/// Node inputs are two ordered, 32-byte digests, so the label of each
/// operation is what tells a leaf from a node.
pub trait RosterHash {
    fn leaf(row: &[u8]) -> [u8; 32];
    fn node(left: [u8; 32], right: [u8; 32]) -> [u8; 32];
}

fn width(n: usize) -> usize {
    let mut width = 1;
    while width < n {
        width *= 2;
    }
    width
}

fn subtree<H: RosterHash>(rows: &[u8], start: usize, width: usize) -> [u8; 32] {
    if width == 1 {
        let pos = ROW * start;
        if pos >= rows.len() {
            return [0; 32];
        }
        let (_, rest) = rows.split_at(pos);
        let (row, _) = rest.split_at(ROW);
        return H::leaf(row);
    }
    let half = width / 2;
    let left = subtree::<H>(rows, start, half);
    let right = subtree::<H>(rows, start + half, half);
    H::node(left, right)
}

/// Hash the exact roster bytes in seat order. Extend the bottom level to
/// a power of two with zero digests. A padded internal node is still hashed.
/// The native entry point returns zero for invalid standalone calls.
fn roster_root<H: RosterHash>(rows: &[u8]) -> [u8; 32] {
    let n = rows.len() / ROW;
    if n == 0 || n > 1024 || n * ROW != rows.len() || !valid_rows(rows, n) {
        return [0; 32];
    }
    subtree::<H>(rows, 0, width(n))
}

// Standard BLAKE3 of one block. This path is for the v5 roster only.
// The tree walk above supplies a 64-byte leaf or a pair of digests.
// Every addition in G is modulo 2^32, irrespective of overflow checks.
type Words = [u32; 16];
type Chaining = [u32; 8];

#[inline(always)]
fn mix(mut v: Words, a: usize, b: usize, c: usize, d: usize, x: u32, y: u32) -> Words {
    let ax = v[a].wrapping_add(v[b]).wrapping_add(x);
    let dx = (v[d] ^ ax).rotate_right(16);
    let cx = v[c].wrapping_add(dx);
    let bx = (v[b] ^ cx).rotate_right(12);
    let ay = ax.wrapping_add(bx).wrapping_add(y);
    let dy = (dx ^ ay).rotate_right(8);
    let cy = cx.wrapping_add(dy);
    let by = (bx ^ cy).rotate_right(7);
    v[a] = ay;
    v[b] = by;
    v[c] = cy;
    v[d] = dy;
    v
}

#[inline(always)]
fn round(v: Words, m: Words) -> Words {
    let v = mix(v, 0, 4, 8, 12, m[0], m[1]);
    let v = mix(v, 1, 5, 9, 13, m[2], m[3]);
    let v = mix(v, 2, 6, 10, 14, m[4], m[5]);
    let v = mix(v, 3, 7, 11, 15, m[6], m[7]);
    let v = mix(v, 0, 5, 10, 15, m[8], m[9]);
    let v = mix(v, 1, 6, 11, 12, m[10], m[11]);
    let v = mix(v, 2, 7, 8, 13, m[12], m[13]);
    mix(v, 3, 4, 9, 14, m[14], m[15])
}

#[inline(always)]
fn permute(m: Words) -> Words {
    [
        m[2], m[6], m[3], m[10], m[7], m[0], m[4], m[13], m[1], m[11], m[12], m[5], m[9], m[14],
        m[15], m[8],
    ]
}

fn compress(cv: Chaining, m: Words, lo: u32, hi: u32, len: u32, flags: u32) -> Chaining {
    output(cv, m, lo, hi, len, flags).0
}

fn output(
    cv: Chaining,
    mut m: Words,
    lo: u32,
    hi: u32,
    len: u32,
    flags: u32,
) -> (Chaining, Chaining) {
    let mut v = [
        cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7], 0x6a09e667, 0xbb67ae85, 0x3c6ef372,
        0xa54ff53a, lo, hi, len, flags,
    ];
    let mut n = 7usize;
    while n > 0 {
        v = round(v, m);
        m = permute(m);
        n -= 1;
    }
    (
        [
            v[0] ^ v[8],
            v[1] ^ v[9],
            v[2] ^ v[10],
            v[3] ^ v[11],
            v[4] ^ v[12],
            v[5] ^ v[13],
            v[6] ^ v[14],
            v[7] ^ v[15],
        ],
        [
            v[8] ^ cv[0],
            v[9] ^ cv[1],
            v[10] ^ cv[2],
            v[11] ^ cv[3],
            v[12] ^ cv[4],
            v[13] ^ cv[5],
            v[14] ^ cv[6],
            v[15] ^ cv[7],
        ],
    )
}

#[inline(always)]
fn padded(data: &[u8], i: usize) -> usize {
    if i < data.len() { data[i] as usize } else { 0 }
}

fn load(data: &[u8]) -> Words {
    let mut m = [0; 16];
    let mut i = 0;
    while i < 16 {
        let j = i * 4;
        m[i] = (padded(data, j)
            + 256 * padded(data, j + 1)
            + 65_536 * padded(data, j + 2)
            + 16_777_216 * padded(data, j + 3)) as u32;
        i += 1;
    }
    m
}

fn write(cv: Chaining) -> [u8; 32] {
    let mut result = [0; 32];
    let mut i = 0;
    while i < 32 {
        result[i] = (cv[i / 4] >> (8 * (i % 4))) as u8;
        i += 1;
    }
    result
}

fn join(left: [u8; 32], right: [u8; 32]) -> [u8; 64] {
    let mut out = [0; 64];
    let mut i = 0;
    while i < 32 {
        out[i] = left[i];
        out[32 + i] = right[i];
        i += 1;
    }
    out
}

fn single(cv: Chaining, mode: u32, input: &[u8]) -> Chaining {
    // Counter 0. CHUNK_START | CHUNK_END | ROOT on the only block.
    compress(cv, load(input), 0, 0, input.len() as u32, mode | 1 | 2 | 8)
}

fn context_key(context: &[u8]) -> Chaining {
    let iv = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    single(iv, 32, context)
}

/// Ordered roster digest. Invalid standalone inputs return zero.
/// Verification calls this only after admission has succeeded.
pub fn standard_root(rows: &[u8]) -> [u8; 32] {
    roster_root::<Standard>(rows)
}

pub struct Standard;

impl RosterHash for Standard {
    fn leaf(row: &[u8]) -> [u8; 32] {
        if row.len() != ROW {
            return [0; 32];
        }
        let key = context_key(b"crosslink_zkp_epoch 2026-12-18 roster leaf v1");
        write(single(key, 64, row))
    }

    fn node(left: [u8; 32], right: [u8; 32]) -> [u8; 32] {
        let key = context_key(b"crosslink_zkp_epoch 2026-12-18 roster node v1");
        write(single(key, 64, &join(left, right)))
    }
}

// The bytes authenticated as the flat input are disjoint slices. A block
// may cross either boundary. Keep only one block on the stack at a time.
type Parts<'a> = (&'a [u8], &'a [u8], &'a [u8]);

fn block_bytes(data: Parts<'_>, start: usize, len: usize) -> [u8; 64] {
    let mut block = [0; 64];
    let mut i = 0;
    while i < len {
        let j = start + i;
        block[i] = if j < data.0.len() {
            data.0[j]
        } else if j < data.0.len() + data.1.len() {
            data.1[j - data.0.len()]
        } else {
            data.2[j - data.0.len() - data.1.len()]
        };
        i += 1;
    }
    block
}

fn keyed_chunk(
    key: Chaining,
    data: Parts<'_>,
    start: usize,
    len: usize,
    counter: u32,
    flags: u32,
) -> (Chaining, Chaining) {
    let mut pos = 0;
    let mut cv = key;
    let mut first = 1;
    while pos + 64 < len {
        let bytes = block_bytes(data, start + pos, 64);
        cv = compress(cv, load(&bytes), counter, 0, 64, 16 + first);
        first = 0;
        pos += 64;
    }
    let n = len - pos;
    let bytes = block_bytes(data, start + pos, n);
    let (tail, _) = bytes.split_at(n);
    output(cv, load(tail), counter, 0, n as u32, flags + 2 + first)
}

// The left subtree is the largest power-of-two number of chunks that
// leaves at least one byte on the right. Only the top output carries ROOT.
fn left_chunks(len: usize) -> usize {
    let mut n = 1;
    while 2048 * n < len {
        n *= 2;
    }
    n
}

fn keyed_tree(
    key: Chaining,
    data: Parts<'_>,
    start: usize,
    len: usize,
    counter: u32,
    root: bool,
) -> Chaining {
    let flags = if root { 24 } else { 16 };
    if len <= 1024 {
        return keyed_chunk(key, data, start, len, counter, flags).0;
    }
    let split = left_chunks(len);
    let n = 1024 * split;
    let a = keyed_tree(key, data, start, n, counter, false);
    let b = keyed_tree(key, data, start + n, len - n, counter + split as u32, false);
    let block = join(write(a), write(b));
    compress(key, load(&block), 0, 0, 64, flags + 4)
}

fn domain_key(label: &[u8]) -> Chaining {
    let v = load(label);
    [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]]
}

/// Keyed BLAKE3 of precisely the ordered flat input, without the frame or
/// transcript. The 1 MiB bound covers all admitted statements and prefixes.
pub fn statement_hash(st: &[u8], rows: &[u8], hints: &[u8]) -> Option<[u8; 32]> {
    if st.len() > 1_048_576 || rows.len() > 1_048_576 || hints.len() > 1_048_576 {
        return None;
    }
    let len = st.len() + rows.len() + hints.len();
    if len > 1_048_576 {
        return None;
    }
    let key = domain_key(b"Crosslink/v3/flat/input");
    let cv = keyed_tree(key, (st, rows, hints), 0, len, 0, true);
    Some(write(cv))
}

/// Extract a token from the front of the unread proof window.
/// Return the token in wire order and the unconsumed window.
#[inline]
pub fn tape_front(proof: &[u8], n: usize) -> Option<(&[u8], &[u8])> {
    if n > proof.len() {
        return None;
    }
    let (token, rest) = proof.split_at(n);
    Some((token, rest))
}

/// Extract a token from the back. Only the order of the tokens is
/// reversed. Byte order inside each token is unchanged.
#[inline]
pub fn tape_back(proof: &[u8], n: usize) -> Option<(&[u8], &[u8])> {
    if n > proof.len() {
        return None;
    }
    let (rest, token) = proof.split_at(proof.len() - n);
    Some((token, rest))
}

/// Decode exactly one little-endian word. Failure consumes no bytes.
#[inline]
fn tape_word(proof: &[u8]) -> Option<(u64, &[u8])> {
    let Some((word, rest)) = tape_front(proof, 8) else {
        return None;
    };
    let value = u32_at(word, 0) as u64 + 4_294_967_296 * u32_at(word, 4) as u64;
    Some((value, rest))
}

/// Read three little-endian limbs for a scalar or grinding nonce. Keep the
/// exact unread window on truncation, including any incomplete final word.
#[inline]
pub fn tape_scalar(proof: &[u8]) -> (Option<(u64, u64, u64)>, &[u8]) {
    let Some((a, rest)) = tape_word(proof) else {
        return (None, proof);
    };
    let Some((b, rest)) = tape_word(rest) else {
        return (None, rest);
    };
    let Some((c, rest)) = tape_word(rest) else {
        return (None, rest);
    };
    (Some((a, b, c)), rest)
}

/// Called only after an exact 32-byte read.
#[inline]
fn tape_digest(bytes: &[u8]) -> [u8; 32] {
    let mut digest = [0; 32];
    digest.copy_from_slice(bytes);
    digest
}

/// Root bytes, the two padded scalar observations in wire order, and the unread window.
pub type TapeRoot<'a> = ([u8; 32], ((u64, u64, u64), (u64, u64, u64)), &'a [u8]);

/// A root read is atomic. Unlike a truncated scalar, a short root consumes nothing.
#[inline]
pub fn tape_root(proof: &[u8]) -> Option<TapeRoot<'_>> {
    let Some((bytes, rest)) = tape_front(proof, 32) else {
        return None;
    };
    let Some((a, tail)) = tape_word(bytes) else {
        return None;
    };
    let Some((b, tail)) = tape_word(tail) else {
        return None;
    };
    let Some((c, tail)) = tape_word(tail) else {
        return None;
    };
    let Some((d, _)) = tape_word(tail) else {
        return None;
    };
    Some((tape_digest(bytes), ((a, b, 0), (c, d, 0)), rest))
}

/// A Merkle sibling is read from the back in its original byte order.
#[inline]
pub fn tape_sibling(proof: &[u8]) -> Option<([u8; 32], &[u8])> {
    let Some((bytes, rest)) = tape_back(proof, 32) else {
        return None;
    };
    Some((tape_digest(bytes), rest))
}

/// Operations used by a commitment and its out-of-domain evaluation.
/// A challenge draw changes the transcript but consumes no proof bytes.
pub trait OodReader {
    type Error;
    fn root(&mut self) -> Result<[u8; 32], Self::Error>;
    fn draw(&mut self);
    fn value(&mut self) -> Result<(), Self::Error>;
}

/// The initial commitment and every nonfinal WHIR commitment use the
/// same order. A short root suppresses all draws. A short value fails
/// only after all the challenges have been drawn.
#[inline]
pub fn read_ood<R: OodReader>(reader: &mut R, mut challenges: usize) -> Result<[u8; 32], R::Error> {
    let root = match reader.root() {
        Ok(root) => root,
        Err(error) => return Err(error),
    };
    while challenges > 0 {
        reader.draw();
        challenges -= 1;
    }
    match reader.value() {
        Ok(()) => Ok(root),
        Err(error) => Err(error),
    }
}

/// Three 64-byte blocks and the number of pending observations.
/// The chain occupies bytes 0..32, followed by up to four tagged slots.
/// Construct via [`tape_buffer`]. External callers cannot forge the count.
///
/// ```compile_fail,E0451
/// let _ = rust_roster::TapeBuffer { blocks: [0; 192], pending: 5 };
/// ```
#[derive(Clone)]
pub struct TapeBuffer {
    blocks: [u8; 192],
    pending: usize,
}

impl TapeBuffer {
    /// Borrow all blocks and copy the count for nonce search.
    ///
    /// ```compile_fail,E0594
    /// let t = rust_roster::tape_buffer(&[0; 32]);
    /// t.snapshot().0[0] = 7;
    /// ```
    #[inline]
    pub fn snapshot(&self) -> (&[u8; 192], usize) {
        (&self.blocks, self.pending)
    }
}

/// The caller supplies the keyed FS/step XOF, split into low and high halves.
pub trait TapeXof {
    fn output(frame: &[u8]) -> ([u8; 32], [u8; 32]);
}

#[inline]
fn tape_write(data: &mut [u8], start: usize, slot: &[u8]) {
    let (_, rest) = data.split_at_mut(start);
    let (target, _) = rest.split_at_mut(32);
    target.copy_from_slice(slot);
}

/// Initialize or reset all three blocks. Old slot bytes never survive a squeeze.
#[inline]
pub fn tape_buffer(chain: &[u8; 32]) -> TapeBuffer {
    let mut blocks = [0; 192];
    tape_write(&mut blocks, 0, chain);
    TapeBuffer { blocks, pending: 0 }
}

#[inline]
pub fn tape_squeeze<H: TapeXof>(state: &mut TapeBuffer) -> [u8; 32] {
    let len = (state.pending / 2 + 1) * 64;
    let (frame, _) = state.blocks.split_at(len);
    let (low, high) = H::output(frame);
    *state = tape_buffer(&high);
    low
}

#[inline]
fn tape_push(state: &mut TapeBuffer, slot: &[u8; 32]) {
    state.pending += 1;
    tape_write(&mut state.blocks, state.pending * 32, slot);
}

/// The caller has serialized three little-endian limbs and a nonzero tag.
#[inline]
pub fn tape_absorb<H: TapeXof>(state: &mut TapeBuffer, slot: &[u8; 32]) {
    if state.pending == 4 {
        tape_squeeze::<H>(state);
        tape_push(state, slot);
    } else {
        tape_push(state, slot);
    }
}

/// Keyed BLAKE3 root output for a single chunk and a zero-extended domain.
pub fn keyed_small_xof(label: &[u8], bytes: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    if label.len() > 32 || bytes.len() > 1024 {
        return None;
    }
    let key = domain_key(label);
    let (low, high) = keyed_chunk(key, (bytes, &[], &[]), 0, bytes.len(), 0, 24);
    Some((write(low), write(high)))
}

/// Exact WHIR parent input in left-right order.
pub fn whir_parent(left: [u8; 32], right: [u8; 32]) -> [u8; 32] {
    let bytes = join(left, right);
    let Some((low, _)) = keyed_small_xof(b"Crosslink/v3/WHIR/node", &bytes) else {
        unreachable!()
    };
    low
}

/// Hash a serialized leaf covering at most one chunk.
pub fn whir_leaf(bytes: &[u8]) -> Option<[u8; 32]> {
    match keyed_small_xof(b"Crosslink/v3/WHIR/leaf", bytes) {
        Some((low, _)) => Some(low),
        None => None,
    }
}

/// Use the fixed IV/seed layout and the low half of the root output.
pub fn verifier_transcript_init(iv: [u8; 32], seed: [u8; 32]) -> [u8; 32] {
    let bytes = join(iv, seed);
    let Some((low, _)) = keyed_small_xof(b"Crosslink/v3/FS/init", &bytes) else {
        unreachable!()
    };
    low
}

pub fn verifier_transcript_step(bytes: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    keyed_small_xof(b"Crosslink/v3/FS/step", bytes)
}

struct VerifierStep;
impl TapeXof for VerifierStep {
    fn output(frame: &[u8]) -> ([u8; 32], [u8; 32]) {
        match verifier_transcript_step(frame) {
            Some(pair) => pair,
            None => unreachable!(),
        }
    }
}

pub fn verifier_tape_init(iv: [u8; 32], seed: [u8; 32]) -> TapeBuffer {
    tape_buffer(&verifier_transcript_init(iv, seed))
}

pub fn verifier_tape_absorb(state: &mut TapeBuffer, slot: &[u8; 32]) {
    tape_absorb::<VerifierStep>(state, slot);
}

pub fn verifier_tape_squeeze(state: &mut TapeBuffer) -> [u8; 32] {
    tape_squeeze::<VerifierStep>(state)
}

fn verifier_put_word(data: &mut [u8; 32], start: usize, word: u64) {
    let (_, tail) = data.split_at_mut(start);
    let (out, _) = tail.split_at_mut(8);
    out.copy_from_slice(&word.to_le_bytes());
}

pub fn verifier_slot(a: u64, b: u64, c: u64, tag: u64) -> [u8; 32] {
    let mut out = [0; 32];
    verifier_put_word(&mut out, 0, a);
    verifier_put_word(&mut out, 8, b);
    verifier_put_word(&mut out, 16, c);
    verifier_put_word(&mut out, 24, tag);
    out
}

fn verifier_get_word(data: &[u8; 32], start: usize) -> u64 {
    let (_, tail) = data.split_at(start);
    let (word, _) = tail.split_at(8);
    let mut out = [0; 8];
    out.copy_from_slice(word);
    u64::from_le_bytes(out)
}

pub fn verifier_words(bytes: &[u8; 32]) -> [u64; 4] {
    [verifier_get_word(bytes, 0), verifier_get_word(bytes, 8),
     verifier_get_word(bytes, 16), verifier_get_word(bytes, 24)]
}

pub const V5_MARKER: [u8; 8] = *b"CFP\x05\x01\x01\0\0";

pub fn v5_initial_domain() -> [u8; 32] {
    let prefix = b"Crosslink flat WHIR BLAKE3";
    let mut input = [0; 34];
    let (head, tail) = input.split_at_mut(26);
    head.copy_from_slice(prefix);
    tail.copy_from_slice(&V5_MARKER);
    let Some((low, _)) = keyed_small_xof(b"Crosslink/v3/domain", &input) else {
        unreachable!()
    };
    low
}
