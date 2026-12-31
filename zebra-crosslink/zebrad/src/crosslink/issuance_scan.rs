use super::*;

pub(crate) async fn total_issuance_from_key(
    internal_handle: NodeHandle,
    ufvks: Vec<zcash_keys::keys::UnifiedFullViewingKey>,
    first_height: ZebBlockHeight,
    last_height: ZebBlockHeight,
) -> Result<Vec<ScanInfo>, String> {
    use std::sync::atomic::Ordering::Relaxed;
    use futures::StreamExt;
    use crosslink_wallet::wallet;
    use wallet::scanner::{PROF, timed};

    let call = internal_handle.call.clone();
    let t_wall = std::time::Instant::now();
    PROF.reset();

    let slashfork_schedule = zebra_chain::parameters::SlashForkSchedule::from_canonical(internal_handle.slashforks.clone());
    let slash_analysis_window = internal_handle.params.staking.slash_analysis_window();
    let mut staking = zebra_state::StakingReplay::new(&internal_handle.network, &slashfork_schedule, slash_analysis_window);
    // The certificate carried by the previously scanned block, to tell whether the next one
    // advances it. `None` until the first block of the range, whose parent is outside it.
    // let mut prev_fat_pointer: Option<FatPointerToTFC> = None; // variable reward disabled
    let mut utxos_per_ufvk = vec![HashSet::<(zcash_primitives::transaction::TxId, u32)>::new(); ufvks.len()]; // NOTE: hashsets here are grow-only
    // The amount each bond that ended held, and whether a slash burned it, by bond key and creation height.
    let mut ended = HashMap::<(zebra_state::BondKey, u32), (u64, bool)>::new();
    let mut t_spend_per_ufvk = vec![false; ufvks.len()];

    let mut scan_infos = Vec::<ScanInfo>::with_capacity(ufvks.len());
    let mut scan_ctxs = Vec::<wallet::scanner::ScanCtx>::with_capacity(ufvks.len());
    for ufvk in &ufvks {
        scan_infos.push(ScanInfo { ufvk: ufvk.encode(&TEST_NETWORK), ..ScanInfo::default() });

        let external_keys = wallet::PreparedKeys::from_ufvk_all(&ufvk);
        let internal_keys = wallet::PreparedKeys::from_ufvk_all_internal(&ufvk);
        let (Some(orchard_external_ovk), Some(orchard_internal_ovk)) = (external_keys.orchard_ovk, internal_keys.orchard_ovk) else {
            return Err("could not create orchard ovks".to_owned());
        };

        let Some((t_addr, t_addr_p2sh, _ua)) = wallet::addrs_from_ufvk(ufvk, 0) else{
            return Err("Could not get an address".to_owned());
        };

        scan_ctxs.push(wallet::scanner::ScanCtx::new(ufvk.clone(), t_addr, t_addr_p2sh, orchard_external_ovk, orchard_internal_ovk));
    }

    // Blocks are requested PREFETCH ahead through the concurrent ReadStateService, so the rocksdb
    // reads and zebra deserialization of the next blocks overlap with scanning this one. The
    // fetch bucket then measures the stall waiting for a block, not the read itself.
    const PREFETCH: usize = 16;
    let read_call = call.clone();
    let mut blocks = std::pin::pin!(futures::stream::iter(first_height.0..=last_height.0)
        .map(move |height| {
            let call = read_call.clone();
            async move { (height, call.read_state(StateReadRequest::Block(ZebBlockHeight(height).into())).await) }
        })
        .buffered(PREFETCH));

    loop {
        let t_fetch = std::time::Instant::now();
        let Some((height, res)) = blocks.next().await else { break };
        PROF.fetch_ns.fetch_add(t_fetch.elapsed().as_nanos() as u64, Relaxed);
        PROF.blocks.fetch_add(1, Relaxed);
        if height % 1000 == 0 {
            tracing::debug!(height, "scanning issuance");
        }
        let block = match res {
            Ok(StateReadResponse::Block(Some(block))) => block,
            Ok(StateReadResponse::Block(None)) => return Err(format!("failed to get block at height {height}")),
            _ => return Err(format!("unexpectedly failed to get block at height {height}: {res:?}")),
        };

        if block.transactions.len() == 0 {
            return Err(format!("block at height {height} had 0 transactions"));
        }

        // The live path burns before the activation block's staking actions.
        if height != 0 && staking.slash_activates_at(ZebBlockHeight(height)) {
            let mut window_blocks = Vec::new();
            for window_height in zebra_state::slash_window(ZebBlockHeight(height), slash_analysis_window) {
                match call.read_state(StateReadRequest::Block(window_height.into())).await {
                    Ok(StateReadResponse::Block(Some(window_block))) => window_blocks.push(window_block),
                    _ => return Err(format!("failed to get block at height {} in the slash window", window_height.0)),
                }
            }
            if let Some(slash) = timed(&PROF.replay_ns, || staking.apply_slash_burns(ZebBlockHeight(height), window_blocks)) {
                tracing::debug!(height, burned_bonds = slash.burned.len(), terminated_finalizers = slash.finalizers.len(), "replayed slashfork burns during issuance scan");
                for (key, (bond, _)) in &slash.burned {
                    ended.insert((*key, bond.created_at.height.0), (u64::from(bond.amount), true));
                }
            }
        }

        for (tx_i, tx) in block.transactions.iter().enumerate() {
            PROF.txs.fetch_add(1, Relaxed);
            let is_coinbase = tx.is_coinbase();
            if tx_i == 0 && ! is_coinbase {
                return Err(format!("no coinbase found at height {height}"));
            }

            // The transparent pass reads zebra's already-decoded inputs and outputs. The txid is
            // hashed only when an output is ours, at most once per tx across the ufvks.
            let mut txid_memo: Option<[u8; 32]> = None;
            let mut txid = || *txid_memo.get_or_insert_with(|| timed(&PROF.txid_ns, || tx.hash().0));
            for (ufvk_i, scan_ctx) in scan_ctxs.iter().enumerate() {
                let inputs = tx.inputs().iter().filter_map(|input| match input {
                    zebra_chain::transparent::Input::PrevOut { outpoint, .. } => Some((outpoint.hash.0, outpoint.index)),
                    _ => None,
                });
                let outputs = tx.outputs().iter().map(|output| output.lock_script.as_raw_bytes());
                let scan_info = &mut scan_infos[ufvk_i];
                let utxos = &mut utxos_per_ufvk[ufvk_i];
                match timed(&PROF.transparent_ns, || wallet::scanner::scan_tx_transparent(scan_info, utxos, scan_ctx, height, is_coinbase, inputs, outputs, &mut txid)) {
                    Ok((_, contains_my_t_spend)) => {
                        t_spend_per_ufvk[ufvk_i] = contains_my_t_spend;
                    }
                    Err(err) => return Err(format!("failed to scan tx {tx_i} at height {height}: {err}")),
                }
            }

            // Only staking txs need the librustzcash view (bond terms, Orchard trial decryption).
            let staking_action = tx.staking_action();
            let parsed = if staking_action.is_some() {
                PROF.staking.fetch_add(1, Relaxed);
                let tx_bytes = match timed(&PROF.serialize_ns, || tx.zcash_serialize_to_vec()) {
                    Ok(bytes) => bytes,
                    Err(err) => return Err(format!("failed to serialize tx {tx_i} at height {height}: {err:?}")),
                };
                match timed(&PROF.parse_ns, || wallet::scanner::parse_tx(&tx_bytes, height)) {
                    Ok(parsed) => Some(parsed),
                    Err(err) => return Err(format!("failed to parse tx {tx_i} at height {height}: {err}")),
                }
            } else {
                None
            };

            if let (Some(staking_action), Some((_, txid_lrz))) = (staking_action, &parsed) {
                debug_assert_eq!(*txid_lrz, tx.hash().0, "txids from zebra/librustzcash disagree");
                if staking_action.kind() == zcash_primitives::transaction::StakingActionKind::Withdraw {
                    let key = staking_action.bond_key().expect("a withdrawal names a bond");
                    if let Some((bond, _)) = staking.bonds.get(&key) {
                        ended.insert((key, bond.created_at.height.0), (u64::from(bond.amount), false));
                    }
                }
                let location = zebra_state::TransactionLocation {
                    height: ZebBlockHeight(height),
                    index: zebra_state::TransactionIndex::from_index(tx_i.try_into().unwrap()),
                };
                let replayed = timed(&PROF.replay_ns, || staking.apply_staking_action(&staking_action, &zebra_chain::transaction::Hash(*txid_lrz), location));
                if let Err(err) = replayed {
                    return Err(format!("failed to replay the staking action of tx {tx_i} at height {height}: {err}"));
                }
            }

            if let Some((tx_lrz, txid_lrz)) = &parsed {
                for (ufvk_i, scan_ctx) in scan_ctxs.iter().enumerate() {
                    let scan_info = &mut scan_infos[ufvk_i];
                    wallet::scanner::scan_tx_staking(scan_info, tx_lrz, *txid_lrz, t_spend_per_ufvk[ufvk_i], height, scan_ctx);
                }
            }
        }

        // PoS issuance is applied once per block, after that block's staking actions, exactly as
        // the live commit path does. VARIABLE REWARD DISABLED: every non-genesis block pays.
        if height != 0 {
            timed(&PROF.replay_ns, || staking.apply_block_reward(&internal_handle.network, ZebBlockHeight(height), &block))
                .map_err(|err| format!("failed to replay the staking reward at height {height}: {err}"))?;
        }

        // Variable reward is disabled: every non-genesis block pays above. Re-enabling it means
        // replaying `zebra_state::new_network::bft::admit_fat_pointer` here per block.
    }

    for scan_info in &mut scan_infos {
        let mut bonds_value = 0;
        let mut kept_bonds = Vec::with_capacity(scan_info.bonds.len());
        for bond in std::mem::take(&mut scan_info.bonds) {
            let live = staking.bonds.get(&bond.pk).filter(|(state, _)| state.created_at.height.0 == bond.create_height);
            let Some((final_val, burned)) = live
                .and_then(|_| staking.value(&bond.pk))
                .map(|value| (value, false))
                .or_else(|| ended.get(&(bond.pk, bond.create_height)).copied())
            else {
                return Err(format!("couldn't find bond {:?}", bond));
            };
            let initial_val: u64 = bond.initial_val;
            let issuance_gained = final_val - initial_val;
            if burned {
                scan_info.burned_bonds_initial_value += initial_val;
                scan_info.burned_bonds_value += issuance_gained;
                scan_info.burned_bonds.push(bond);
            } else {
                bonds_value += issuance_gained;
                kept_bonds.push(bond);
            }
        }

        scan_info.bonds = kept_bonds;
        scan_info.bonds_value = bonds_value;
        scan_info.total_value = scan_info.coinbases_value + scan_info.bonds_value;
    }

    tracing::debug!(elapsed = ?t_wall.elapsed(), "finished issuance scan");
    PROF.report(t_wall.elapsed());
    Ok(scan_infos)
}
