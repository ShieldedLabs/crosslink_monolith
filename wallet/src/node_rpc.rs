//! What the node's wallet RPCs ask of the wallet running in the node's process.
//!
//! The requests that build a transaction are staged for the wallet loop in a one-slot stage per
//! kind, and the caller waits on the channel the loop answers with. The reads copy what the loop
//! last published.

use std::sync::atomic::{AtomicBool, Ordering};

use zcash_primitives::bft::{WalletSendReply, WalletSpendableFunds, WalletStakingActionReply, WalletStakingPositions};
use zcash_primitives::transaction::StakingActionRequest;

use crate::{BASIC_SEND_STAGE, FAUCET_REQUEST, MERGE_NOTES_STAGE, SPENDABLE_FUNDS, STAKING_POSITIONS, STAKING_STAGE, USER_UFVK_STRING};

/// Whether this node runs a wallet loop to take the requests these functions stage: the GUI
/// wallet, or the headless one unless `crosslink.disable_the_headless_wallet` is set. Set by
/// `zebrad start` before it starts the loop.
pub static RUNS_A_WALLET_LOOP: AtomicBool = AtomicBool::new(false);

const NO_WALLET_LOOP: &str =
    "this node runs no wallet (crosslink.disable_the_headless_wallet is set), so it cannot build the transaction";

fn runs_a_wallet_loop() -> bool {
    RUNS_A_WALLET_LOOP.load(Ordering::SeqCst)
}

pub fn faucet(address: String) -> Result<u64, String> {
    let closure = FAUCET_REQUEST.lock().unwrap().clone();
    match closure {
        Some(closure) => (closure.0)(address),
        None => Err("No faucet available".to_owned()),
    }
}

pub fn ufvk() -> Option<String> {
    USER_UFVK_STRING.lock().unwrap().clone()
}

pub fn staking_positions() -> WalletStakingPositions {
    STAKING_POSITIONS.lock().unwrap().clone()
}

/// `None` until the wallet's first sync pass completes.
pub fn spendable_funds() -> Option<WalletSpendableFunds> {
    SPENDABLE_FUNDS.lock().unwrap().clone()
}

pub async fn staking_action(request: StakingActionRequest) -> Result<WalletStakingActionReply, String> {
    if !runs_a_wallet_loop() {
        return Err(NO_WALLET_LOOP.to_string());
    }
    let rx = {
        let mut lock = STAKING_STAGE.lock().unwrap();
        match &*lock {
            Some((_, tx)) if !tx.is_closed() => return Err("Another stake in progress, please try again soon".to_string()),
            // Free, or held by a request whose caller has gone (an RPC client that timed out)
            // before the wallet took it. That request is dropped unsent.
            _ => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                *lock = Some((request, tx));
                rx
            }
        }
    };
    rx.await.map_err(|err| format!("{err}"))?
}

pub async fn basic_send(value_zats: u64, address: String) -> Result<WalletSendReply, String> {
    if !runs_a_wallet_loop() {
        return Err(NO_WALLET_LOOP.to_string());
    }
    let rx = {
        let mut lock = BASIC_SEND_STAGE.lock().unwrap();
        match &*lock {
            Some((_, _, tx)) if !tx.is_closed() => return Err("Another send in progress, please try again soon".to_string()),
            // As with staking, a request whose caller has gone doesn't hold the stage.
            _ => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                *lock = Some((value_zats, address, tx));
                rx
            }
        }
    };
    rx.await.map_err(|err| format!("{err}"))?
}

/// The transaction id of the submitted consolidation.
pub async fn merge_notes() -> Result<String, String> {
    if !runs_a_wallet_loop() {
        return Err(NO_WALLET_LOOP.to_string());
    }
    let rx = {
        let mut lock = MERGE_NOTES_STAGE.lock().unwrap();
        match &*lock {
            Some(tx) if !tx.is_closed() => return Err("Another merge in progress, please try again soon".to_string()),
            _ => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                *lock = Some(tx);
                rx
            }
        }
    };
    rx.await.map_err(|err| format!("{err}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{take_staged_basic_send, take_staged_merge_notes, take_staged_staking_action};
    use rand::{Rng, RngCore, SeedableRng};
    use zcash_primitives::transaction::TxId;

    type Answer = Result<TxId, String>;

    // `RUNS_A_WALLET_LOOP` is process-wide, and the test harness runs tests on several threads.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    // Kind 0 is wallet_staking_action and kind 1 is wallet_basic_send. The request's id rides in the
    // bond key or the amount, so what the wallet takes can be traced back to its caller.
    async fn call(kind: usize, id: u64) -> Answer {
        if kind == 0 {
            let mut bond_key = [0u8; 32];
            bond_key[..8].copy_from_slice(&id.to_le_bytes());
            staking_action(StakingActionRequest::BeginDelegationUnbonding { bond_key: zcash_primitives::bft::BondKey(bond_key) })
                .await
                .map(|reply| reply.txid)
        } else {
            basic_send(id, "utest1notparsedhere".to_string()).await.map(|reply| reply.txid)
        }
    }

    // The txid the wallet answers request `id` with, so each answer can be traced to its request.
    fn txid_for(id: u64) -> TxId {
        let mut txid = [0u8; 32];
        txid[..8].copy_from_slice(&id.to_le_bytes());
        TxId::from_bytes(txid)
    }

    // The request's id and what answers its caller, as the wallet loop answers it: a stake with
    // the action's reply, a send with the txid's.
    type WalletAnswerer = Box<dyn FnOnce(u64) + Send>;
    fn wallet_take(kind: usize) -> Option<(u64, WalletAnswerer)> {
        if kind == 0 {
            take_staged_staking_action().map(|(request, sender)| match request {
                StakingActionRequest::BeginDelegationUnbonding { bond_key } => {
                    let answer: WalletAnswerer = Box::new(move |id| {
                        let _ = sender.send(Ok(WalletStakingActionReply {
                            txid: txid_for(id),
                            kind: Some(zcash_primitives::transaction::StakingActionKind::BeginDelegationUnbonding),
                            bond_key: Some(bond_key),
                        }));
                    });
                    (u64::from_le_bytes(bond_key.0[..8].try_into().unwrap()), answer)
                }
                other => panic!("the wallet took a request no caller made: {other:?}"),
            })
        } else {
            take_staged_basic_send().map(|(value_zats, _, sender)| {
                let answer: WalletAnswerer = Box::new(move |id| {
                    let _ = sender.send(Ok(WalletSendReply { txid: txid_for(id) }));
                });
                (value_zats, answer)
            })
        }
    }

    async fn settle() {
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Caller { Waiting, TakenByWallet, GaveUp, Done }

    // The wallet RPCs hand their request to the wallet loop through a one-slot stage per kind, and
    // wait for its answer. Each case draws whether the node runs a wallet loop, then a random run of
    // RPC calls of both kinds, callers that give up (an RPC client timing out drops the call), and a
    // wallet loop that takes staged requests and answers the ones it took, in any order. The
    // functions under test are the real ones, and the wallet takes with the functions its loop uses.
    //
    // Without a wallet loop every call is answered at once with an error naming the setting. With
    // one, a call is refused exactly while another caller of its kind still waits on the stage, a
    // request whose caller gave up never holds the stage and is never taken by the wallet, the wallet
    // takes each live request once, and every caller still waiting gets the answer to its own request.
    //
    // Every run draws a fresh seed (set CROSSLINK_FUZZ_SEED to replay one).
    #[tokio::test]
    async fn wallet_rpcs_stage_one_live_request_per_kind_and_drop_the_ones_whose_caller_gave_up() {
        let _one = ONE_AT_A_TIME.lock().await;

        // Consolidation uses the same one-live-caller rule as send and stake. Test it without a
        // wallet, with a competing caller, and after a caller disconnects.
        MERGE_NOTES_STAGE.lock().unwrap().take();
        RUNS_A_WALLET_LOOP.store(false, Ordering::SeqCst);
        let disabled = merge_notes().await;
        assert!(matches!(&disabled, Err(reason) if reason.contains("disable_the_headless_wallet")), "merge without a wallet: {disabled:?}");
        RUNS_A_WALLET_LOOP.store(true, Ordering::SeqCst);
        let first = tokio::spawn(merge_notes());
        settle().await;
        let second = merge_notes().await;
        assert!(matches!(&second, Err(reason) if reason.contains("in progress")), "second merge: {second:?}");
        first.abort();
        let _ = first.await;
        assert!(take_staged_merge_notes().is_none());
        let live = tokio::spawn(merge_notes());
        settle().await;
        take_staged_merge_notes().unwrap().send(Ok("merge txid".to_string())).unwrap();
        assert_eq!(live.await.unwrap(), Ok("merge txid".to_string()));

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let (mut refused, mut replaced, mut skipped, mut answered, mut answered_late, mut no_wallet) = (0, 0, 0, 0, 0, 0);
        let mut next_id = 1u64;

        for case_i in 0..300 {
            let runs_wallet = rng.gen_bool(0.8);
            RUNS_A_WALLET_LOOP.store(runs_wallet, Ordering::SeqCst);
            STAKING_STAGE.lock().unwrap().take();
            BASIC_SEND_STAGE.lock().unwrap().take();
            let mut callers: Vec<(usize, u64, Caller, tokio::task::JoinHandle<Answer>)> = Vec::new();
            let mut staged: [Option<u64>; 2] = [None, None];
            let mut stage_holds_a_gone_caller = [false; 2];
            let mut taken: Vec<(usize, u64, WalletAnswerer)> = Vec::new();
            let mut log = Vec::new();

            for _ in 0..rng.gen_range(1..60) {
                let kind = rng.gen_range(0..2);
                match rng.gen_range(0..10) {
                    0..=3 => {
                        let id = next_id;
                        next_id += 1;
                        log.push(format!("call {kind} #{id}"));
                        let mut task = tokio::spawn(call(kind, id));
                        settle().await;
                        let case = format!("seed {seed} case {case_i}: {log:?}");
                        if !runs_wallet {
                            assert!(task.is_finished(), "{case}: no answer from a node without a wallet loop");
                            let msg = (&mut task).await.unwrap().expect_err(&case);
                            assert!(msg.contains("disable_the_headless_wallet"), "{case}: {msg}");
                            no_wallet += 1;
                            callers.push((kind, id, Caller::Done, task));
                        } else if staged[kind].is_some() {
                            assert!(task.is_finished(), "{case}: a call waits while another caller of its kind waits on the stage");
                            let msg = (&mut task).await.unwrap().expect_err(&case);
                            assert!(msg.contains("in progress"), "{case}: {msg}");
                            refused += 1;
                            callers.push((kind, id, Caller::Done, task));
                        } else {
                            assert!(!task.is_finished(), "{case}: a call to a free stage was answered before the wallet took it");
                            if stage_holds_a_gone_caller[kind] {
                                replaced += 1;
                            }
                            stage_holds_a_gone_caller[kind] = false;
                            staged[kind] = Some(id);
                            callers.push((kind, id, Caller::Waiting, task));
                        }
                    }
                    4 | 5 => {
                        let live: Vec<usize> = (0..callers.len()).filter(|&i| matches!(callers[i].2, Caller::Waiting | Caller::TakenByWallet)).collect();
                        if live.is_empty() {
                            continue;
                        }
                        let i = live[rng.gen_range(0..live.len())];
                        log.push(format!("caller #{} gives up", callers[i].1));
                        callers[i].3.abort();
                        settle().await;
                        if callers[i].2 == Caller::Waiting {
                            staged[callers[i].0] = None;
                            stage_holds_a_gone_caller[callers[i].0] = true;
                        }
                        callers[i].2 = Caller::GaveUp;
                    }
                    6..=7 if runs_wallet => {
                        log.push(format!("wallet takes {kind}"));
                        let case = format!("seed {seed} case {case_i}: {log:?}");
                        let took = wallet_take(kind);
                        assert_eq!(took.as_ref().map(|t| t.0), staged[kind], "{case}: the wallet took the wrong request");
                        if stage_holds_a_gone_caller[kind] {
                            skipped += 1;
                        }
                        stage_holds_a_gone_caller[kind] = false;
                        if let Some((id, sender)) = took {
                            staged[kind] = None;
                            callers.iter_mut().find(|c| c.1 == id).unwrap().2 = Caller::TakenByWallet;
                            taken.push((kind, id, sender));
                        }
                    }
                    8..=9 if !taken.is_empty() => {
                        let (kind, id, answer) = taken.swap_remove(rng.gen_range(0..taken.len()));
                        log.push(format!("wallet answers #{id}"));
                        answer(id);
                        settle().await;
                        let case = format!("seed {seed} case {case_i}: {log:?}");
                        let caller = callers.iter_mut().find(|c| c.1 == id).unwrap();
                        if caller.2 == Caller::TakenByWallet {
                            assert!(caller.3.is_finished(), "{case}: the caller did not get the wallet's answer");
                            let answer = (&mut caller.3).await.unwrap();
                            assert_eq!(answer, Ok(txid_for(id)), "{case}");
                            if staged[kind].is_some() {
                                answered_late += 1;
                            }
                            caller.2 = Caller::Done;
                            answered += 1;
                        }
                    }
                    _ => {}
                }
                let case = format!("seed {seed} case {case_i}: {log:?}");
                for c in &callers {
                    if matches!(c.2, Caller::Waiting | Caller::TakenByWallet) {
                        assert!(!c.3.is_finished(), "{case}: caller #{} got an answer before the wallet gave one", c.1);
                    }
                }
            }
            for c in &callers {
                c.3.abort();
            }
        }
        STAKING_STAGE.lock().unwrap().take();
        BASIC_SEND_STAGE.lock().unwrap().take();
        RUNS_A_WALLET_LOOP.store(false, Ordering::SeqCst);
        eprintln!("refused {refused}, replaced a gone caller {replaced}, wallet skipped a gone caller {skipped}, answered {answered} ({answered_late} while the next waited), no wallet {no_wallet}");
        assert!(refused > 100 && replaced > 50 && skipped > 50 && answered > 100 && answered_late > 20 && no_wallet > 100, "seed {seed}: too few cases reached every path");
    }
}
