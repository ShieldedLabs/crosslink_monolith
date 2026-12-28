use crate::*;
use crate::bft::{ ScanInfo, ScanBond, ScanFinalizer };
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ScanCtx {
    pub ufvk: zcash_keys::keys::UnifiedFullViewingKey,
    pub t_addr: TransparentAddress,
    pub t_addr_p2sh: TransparentAddress,
    /// Lock scripts of the two addresses above. Outputs are matched by comparing script bytes,
    /// so the transparent pass parses nothing and derives nothing per output.
    pub p2pkh_script: Vec<u8>,
    pub p2sh_script: Vec<u8>,
    pub orchard_external_ovk: orchard::keys::OutgoingViewingKey,
    pub orchard_internal_ovk: orchard::keys::OutgoingViewingKey,
}

impl ScanCtx {
    pub fn new(
        ufvk: zcash_keys::keys::UnifiedFullViewingKey,
        t_addr: TransparentAddress,
        t_addr_p2sh: TransparentAddress,
        orchard_external_ovk: orchard::keys::OutgoingViewingKey,
        orchard_internal_ovk: orchard::keys::OutgoingViewingKey,
    ) -> Self {
        let p2pkh_script = lock_script(&t_addr);
        let p2sh_script = lock_script(&t_addr_p2sh);
        Self { ufvk, t_addr, t_addr_p2sh, p2pkh_script, p2sh_script, orchard_external_ovk, orchard_internal_ovk }
    }
}

/// The standard lock script of a transparent address, byte for byte as it appears in an output.
pub fn lock_script(addr: &TransparentAddress) -> Vec<u8> {
    match addr {
        TransparentAddress::PublicKeyHash(hash) => {
            let mut script = Vec::with_capacity(25);
            script.extend_from_slice(&[0x76, 0xa9, 0x14]); // OP_DUP OP_HASH160 push20
            script.extend_from_slice(hash);
            script.extend_from_slice(&[0x88, 0xac]); // OP_EQUALVERIFY OP_CHECKSIG
            script
        }
        TransparentAddress::ScriptHash(hash) => {
            let mut script = Vec::with_capacity(23);
            script.extend_from_slice(&[0xa9, 0x14]); // OP_HASH160 push20
            script.extend_from_slice(hash);
            script.push(0x87); // OP_EQUAL
            script
        }
    }
}

// Profiling for total_issuance_from_key: nanoseconds per phase plus the unit counts that drive
// each phase. Atomics so the scan functions keep plain signatures and the async block fetch can
// be timed inline.
pub struct ScanProf {
    pub fetch_ns: AtomicU64,
    pub serialize_ns: AtomicU64,
    pub txid_ns: AtomicU64,
    pub replay_ns: AtomicU64,
    pub parse_ns: AtomicU64,
    pub transparent_ns: AtomicU64,
    pub orchard_ns: AtomicU64,

    pub blocks: AtomicU64,
    pub txs: AtomicU64,
    pub staking: AtomicU64,
    pub vouts: AtomicU64,
    pub trial_decrypts: AtomicU64,
}

pub static PROF: ScanProf = ScanProf {
    fetch_ns: AtomicU64::new(0),
    serialize_ns: AtomicU64::new(0),
    txid_ns: AtomicU64::new(0),
    replay_ns: AtomicU64::new(0),
    parse_ns: AtomicU64::new(0),
    transparent_ns: AtomicU64::new(0),
    orchard_ns: AtomicU64::new(0),

    blocks: AtomicU64::new(0),
    txs: AtomicU64::new(0),
    staking: AtomicU64::new(0),
    vouts: AtomicU64::new(0),
    trial_decrypts: AtomicU64::new(0),
};

#[inline]
pub fn timed<T>(slot: &AtomicU64, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    slot.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
    r
}

impl ScanProf {
    pub fn reset(&self) {
        for a in [&self.fetch_ns, &self.serialize_ns, &self.txid_ns, &self.replay_ns, &self.parse_ns,
                  &self.transparent_ns, &self.orchard_ns, &self.blocks, &self.txs,
                  &self.staking, &self.vouts, &self.trial_decrypts] {
            a.store(0, Relaxed);
        }
    }

    pub fn report(&self, wall: Duration) {
        let g = |a: &AtomicU64| a.load(Relaxed);
        let txs = g(&self.txs).max(1);
        let wall_ns = wall.as_nanos() as u64;
        let mut sum = 0u64;
        for (name, slot) in [("fetch", &self.fetch_ns), ("serialize", &self.serialize_ns),
                             ("zebra_txid", &self.txid_ns),
                             ("replay", &self.replay_ns), ("parse", &self.parse_ns),
                             ("transparent", &self.transparent_ns), ("orchard", &self.orchard_ns)] {
            let ns = g(slot);
            sum += ns;
            tracing::debug!(name: "wallet.scan_profile", stage = name, elapsed_ns = ns, wall_pct = 100.0 * ns as f64 / wall_ns.max(1) as f64, us_per_tx = ns as f64 / 1e3 / txs as f64);
        }
        let rest = wall_ns.saturating_sub(sum);
        tracing::debug!(name: "wallet.scan_profile", stage = "unaccounted", elapsed_ns = rest, wall_pct = 100.0 * rest as f64 / wall_ns.max(1) as f64, us_per_tx = rest as f64 / 1e3 / txs as f64);
        tracing::debug!(name: "wallet.scan_counts", blocks = g(&self.blocks), transactions = g(&self.txs), staking = g(&self.staking), outputs = g(&self.vouts), trial_decrypts = g(&self.trial_decrypts), elapsed_ns = wall_ns);
    }
}

/// librustzcash view of a tx plus its txid, for the parts of the scan that need shielded data.
pub fn parse_tx(tx_bytes: &[u8], height: u32) -> Result<(Transaction, [u8; 32]), String> {
    let block_h = LRZBlockHeight::from_u32(height);
    match Transaction::read(tx_bytes, BranchId::for_height(&TEST_NETWORK, block_h)) {
        Ok(tx) => {
            let txid = <[u8; 32]>::from(tx.txid());
            Ok((tx, txid))
        }
        Err(err) => Err(format!("{err:?}")),
    }
}

/// Transparent pass over one tx for one ufvk, on whatever the caller already has decoded:
/// `inputs` yields (prevout txid, index), `outputs` yields (value in zats, lock-script bytes) in
/// vout order. `txid` is called only when an output is ours; the caller memoizes it across ufvks.
/// A coinbase counts the value of its outputs to the P2PKH address: what the miner was paid,
/// fees included, after the staking share the subsidy withholds from Crosslink's activation on.
/// Returns (new_info, contains_my_t_spend).
pub fn scan_tx_transparent<'a>(
    info: &mut ScanInfo,
    utxos: &mut HashSet<(TxId, u32)>,
    ctx: &ScanCtx,
    height: u32,
    is_coinbase: bool,
    inputs: impl Iterator<Item = ([u8; 32], u32)>,
    outputs: impl Iterator<Item = (u64, &'a [u8])>,
    txid: &mut impl FnMut() -> [u8; 32],
) -> Result<(bool, bool), String> {
    info.max_height_seen = info.max_height_seen.max(height);

    let mut contains_my_t_spend = false;
    for (prev_txid, n) in inputs {
        if utxos.contains(&(TxId::from_bytes(prev_txid), n)) {
            contains_my_t_spend = true;
        }
    }

    // track received UTXOs so we can later determine if we spent that UTXO on a staking action
    let mut coinbase_to_us = false;
    let mut coinbase_value = 0u64;
    for (out_i, (value, script)) in outputs.enumerate() {
        PROF.vouts.fetch_add(1, Relaxed);
        let p2pkh = script == ctx.p2pkh_script.as_slice();
        if p2pkh || script == ctx.p2sh_script.as_slice() {
            if is_coinbase && p2pkh {
                coinbase_to_us = true;
                coinbase_value += value;
            }
            let outpoint = (TxId::from_bytes(txid()), out_i as u32);
            if ! utxos.insert(outpoint) {
                return Err(format!("multiple receipts of the same UTXO: {:?}", outpoint));
            }
        }
    }

    let mut new_info = false;
    if coinbase_to_us {
        new_info = true;
        info.coinbases_c += 1;
        info.coinbases_value += coinbase_value;
        debug_assert!(info.coinbase_max_height < height, "expected linear iteration");
        info.coinbase_max_height = height;
    }

    Ok((new_info, contains_my_t_spend))
}

/// Staking pass over one parsed tx for one ufvk. `contains_my_t_spend` comes from the
/// transparent pass of the same tx. Returns whether a bond was recorded.
pub fn scan_tx_staking(info: &mut ScanInfo, tx: &Transaction, txid: [u8; 32], contains_my_t_spend: bool, height: u32, ctx: &ScanCtx) -> bool {
    let Some(staking_action) = tx.staking_action() else { return false };
    // Create and Convert both mint a bond (Convert is funded by the finalizer bank,
    // but the fee-paying notes are still ours)
    let Some((target, amount_zats, _salt)) = staking_action.bond_terms() else { return false };
    let unique_pubkey = staking_action.unique_pubkey();
    if contains_my_t_spend {
        tracing::debug!(name: "wallet.staking_payment", pool = "transparent", public_key = %unique_pubkey);
    }
    let mut is_my_staking_action = contains_my_t_spend;

    if ! is_my_staking_action {
        if let Some(bundle) = tx.ironwood_bundle() {
            is_my_staking_action = timed(&PROF.orchard_ns, || {
                for action in bundle.actions() {
                    let action: &orchard::Action<_> = action; // type-check
                    let domain = orchard::note_encryption::OrchardDomain::for_action(action);

                    for ovk in [&ctx.orchard_external_ovk, &ctx.orchard_internal_ovk] {
                        PROF.trial_decrypts.fetch_add(1, Relaxed);
                        if let Some((_note, _addr, _send_memo)) = try_output_recovery_with_ovk(
                            &domain,
                            ovk,
                            action,
                            action.cv_net(),
                            &action.encrypted_note().out_ciphertext
                        ) {
                            tracing::debug!(name: "wallet.staking_payment", pool = "orchard", public_key = %unique_pubkey);
                            return true;
                        }
                    }
                }
                false
            });
        }
    }

    if ! is_my_staking_action {
        return false;
    }

    info.bonds.push(ScanBond {
        pk: unique_pubkey,
        initial_val: amount_zats,
        create_txid: TxId::from_bytes(txid),
        create_height: height,
    });
    // A conversion's bond is paid from the finalizer's bank and signed by the finalizer, so
    // paying for one ties that finalizer to this key. The caller fills in its earnings.
    if staking_action.kind() == zcash_primitives::transaction::StakingActionKind::ConvertFinalizerRewardToDelegationBond {
        match info.finalizers.iter_mut().find(|finalizer| finalizer.pub_key == target) {
            Some(finalizer) => finalizer.converted_by_key = true,
            None => info.finalizers.push(ScanFinalizer { pub_key: target, converted_by_key: true, ..ScanFinalizer::default() }),
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx() -> ScanCtx {
        let usk = UnifiedSpendingKey::from_seed(&TEST_NETWORK, &[7; 32], zip32::AccountId::ZERO).unwrap();
        let ufvk = usk.to_unified_full_viewing_key();
        let external_ovk = PreparedKeys::from_ufvk_all(&ufvk).orchard_ovk.unwrap();
        let internal_ovk = PreparedKeys::from_ufvk_all_internal(&ufvk).orchard_ovk.unwrap();
        let (t_addr, t_addr_p2sh, _ua) = addrs_from_ufvk(&ufvk, 0).unwrap();
        ScanCtx::new(ufvk, t_addr, t_addr_p2sh, external_ovk, internal_ovk)
    }

    /// Scans one coinbase paying `miner_zats` to the key and `other_zats` to someone else.
    fn scan_coinbase(ctx: &ScanCtx, miner_zats: u64, other_zats: u64) -> ScanInfo {
        let mut info = ScanInfo::default();
        let mut utxos = HashSet::new();
        let other_script = lock_script(&TransparentAddress::PublicKeyHash([0xaa; 20]));
        let outputs = [(miner_zats, ctx.p2pkh_script.as_slice()), (other_zats, other_script.as_slice())];
        let (new_info, _) = scan_tx_transparent(&mut info, &mut utxos, ctx, 40_000, true, std::iter::empty(), outputs.into_iter(), &mut || [1; 32]).unwrap();
        assert!(new_info);
        info
    }

    /// From Crosslink's activation the subsidy withholds the staking share, so a coinbase pays
    /// the miner 2.5 cTAZ plus fees: the scan counts that, not a full 5 cTAZ subsidy.
    #[test]
    fn coinbase_counts_what_the_miner_was_paid() {
        let info = scan_coinbase(&test_ctx(), 250_015_000, 125_000_000);
        assert_eq!(info.coinbases_c, 1);
        assert_eq!(info.coinbases_value, 250_015_000);
    }

    /// Before activation a coinbase paid the miner the full 5 cTAZ, which the scan counted all along.
    #[test]
    fn coinbase_counts_what_the_miner_was_paid_control() {
        let info = scan_coinbase(&test_ctx(), 500_000_000, 125_000_000);
        assert_eq!(info.coinbases_c, 1);
        assert_eq!(info.coinbases_value, 500_000_000);
    }
}
