//! Decision history must rebuild the same voting context as live admission.

use super::*;

/// `pointer` with one byte of its first signature changed.
fn damaged(pointer: &FatPointerToTFC) -> FatPointerToTFC {
    let mut signatures = pointer.certificate.signatures().to_vec();
    signatures[0].body_mut()[0] ^= 1;
    let certificate = Certificate::from_parts(*pointer.certificate.signer_bitmap(), signatures).unwrap();
    FatPointerToTFC { certificate, ..pointer.clone() }
}

fn reload(f: &mut HostFixture) {
    *BFT_CHAIN.write().unwrap() = BftChain::new();
    DECIDED_TIP.send_replace(None);
    f.runner = BftRunner::new(
        None,
        &crate::Config::default(),
        &f.read,
        &mut f.writer,
        f.runtime.handle().clone(),
    );
    // Exercise the production restore path, without launching a signer.
    f.runner.restore(&f.read, &mut f.writer);
}

#[test]
fn every_prefix_rebuilds_the_same_voting_context() {
    isolated_host_test(
        "replay::every_prefix_rebuilds_the_same_voting_context",
        || {
            let _init = zebra_test::init();
            let mut f = HostFixture::new(5);
            let keys = [19u8, 18].map(test_hot_key);
            let identity = |i: usize| identity_of_key(&keys[i]);
            let mut signer = 0;
            // Repeated aggregate, changed weight, empty aggregate, removed key, restored key.
            for (h, (next, weight)) in [(0, 10), (0, 10), (0, 11), (0, 0), (1, 7), (0, 8)]
                .into_iter()
                .enumerate()
            {
                f.aggregate(h as u32, Some(vec![(identity(next), weight)]));
                let block = f.block(h as u32, h as u32);
                let height = BftHeight64::from_index(h);
                let mut pointer = FatPointerToTFC::from_parts(block.blake3_hash(), height, 0, Certificate::EMPTY);
                if h > 0 {
                    let voting = f
                        .runner
                        .rules
                        .next_voting_roster(&BFT_CHAIN.read().unwrap());
                    // The roster has one seat, so the signer signs at position 0.
                    pointer = certificate(
                        pointer.vote_for_block_without_finalizer_public_key,
                        std::slice::from_ref(&keys[signer]),
                        &[0],
                        &voting.vote_namespace,
                    );
                    assert!(certificate_is_valid(&pointer, height, &voting));
                }
                let decision = (block, pointer);
                assert!(matches!(
                    f.store(Source::Fetched, &decision),
                    Ok(Stored::Decided)
                ));
                let live = DECIDED_TIP.borrow().clone().unwrap();
                let voters = BFT_CHAIN.read().unwrap().voting_rosters.clone();
                let sequence = f.writer.finalized_state.db.test_sequence_number();
                reload(&mut f);
                let chain = BFT_CHAIN.read().unwrap();
                let restored = DECIDED_TIP.borrow().clone().unwrap();
                assert_eq!(restored.height, height);
                assert_eq!(restored.block_hash, live.block_hash);
                assert_eq!(restored.certificate, live.certificate);
                assert_eq!(restored.final_snapshot, live.final_snapshot);
                assert_eq!(restored.roster_watermark, live.roster_watermark);
                assert_eq!(restored.next_voting, live.next_voting);
                assert_eq!(chain.voting_rosters, voters);
                assert_eq!(chain.hash_to_height.len(), h + 1);
                assert_eq!(chain.hash_to_height[&restored.block_hash], height);
                assert_eq!(f.writer.finalized_state.db.test_sequence_number(), sequence);
                assert!(!bft_is_dropped() && !bft_is_suspended());
                // Check the exact key eligible at the next height, including the ghost roster.
                if weight != 0 {
                    signer = next;
                }
                assert_eq!(restored.next_roster.len(), 1);
                assert_eq!(restored.next_roster[0].pub_key, identity(signer));
                assert_eq!(
                    restored.next_roster[0].stake,
                    if weight == 0 { 11 } else { weight }
                );
            }
        },
    );
}

#[test]
fn a_bad_certificate_cannot_mark_an_absent_snapshot_as_decided() {
    isolated_host_test(
        "replay::a_bad_certificate_cannot_mark_an_absent_snapshot_as_decided",
        || {
            let _init = zebra_test::init();
            let mut f = HostFixture::new(0);
            f.genesis();
            let (block, mut pointer) = f.decision(1, 1);
            let snapshot = Hash(block.snapshot_block_hash().0);
            let valid = pointer.clone();
            pointer = damaged(&pointer);
            f.writer
                .finalized_state
                .db
                .write_bft_decision(block.height, &block, &pointer)
                .unwrap();
            reload(&mut f);
            assert_eq!(decided_len(), 1);
            assert!(bft_is_suspended());
            assert!(!is_decided_missing_pow_block(snapshot));
            assert!(f.runner.stored_from.is_none());
            f.writer
                .finalized_state
                .db
                .write_bft_decision(block.height, &block, &valid)
                .unwrap();
            reload(&mut f);
            assert_eq!(decided_len(), 1);
            assert!(bft_is_suspended());
            assert!(is_decided_missing_pow_block(snapshot));
            assert_eq!(f.runner.stored_from, Some(BftHeight64(1)));
        },
    );
}


/// Snapshot arrival cannot authorize replay while the saved decision's certificate
/// remains invalid. Repairing that exact pair then completes the verified prefix.
#[test]
fn snapshot_arrival_does_not_release_a_bad_stored_certificate() {
    isolated_host_test(
        "replay::snapshot_arrival_does_not_release_a_bad_stored_certificate",
        || {
            let _init = zebra_test::init();
            let mut f = HostFixture::new(0);
            f.genesis();
            let genesis = DECIDED_TIP.borrow().clone().unwrap();
            let (block, valid) = f.decision(1, 1);
            let snapshot = Hash(block.snapshot_block_hash().0);
            let bad = damaged(&valid);
            f.writer
                .finalized_state
                .db
                .write_bft_decision(block.height, &block, &bad)
                .unwrap();
            reload(&mut f);
            assert_eq!(decided_len(), 1);
            assert!(bft_is_suspended() && !bft_is_dropped());
            assert!(!is_decided_missing_pow_block(snapshot));
            assert_eq!(
                DECIDED_TIP.borrow().as_ref().unwrap().block_hash,
                genesis.block_hash
            );

            // Use the fixture's ordinary checked-block and aggregate seams. The
            // decision still has the bad certificate after its context arrives.
            f.writer
                .commit_checkpoint_verified(host_pow_block(1).into())
                .unwrap();
            f.aggregate(1, Some(host_stakes(11)));
            let sequence = f.writer.finalized_state.db.test_sequence_number();
            reload(&mut f);
            assert_eq!(decided_len(), 1);
            assert!(bft_is_suspended() && !bft_is_dropped());
            assert!(!is_decided_missing_pow_block(snapshot));
            assert!(f.runner.stored_from.is_none());
            assert_eq!(f.writer.finalized_state.db.test_sequence_number(), sequence);
            assert_eq!(
                DECIDED_TIP.borrow().as_ref().unwrap().block_hash,
                genesis.block_hash
            );
            assert!(!has_tenderlink_task());

            assert!(matches!(
                f.store(Source::Fetched, &(block.clone(), valid.clone())),
                Ok(Stored::Decided)
            ));
            assert_eq!(decided_len(), 2);
            assert!(!bft_is_suspended() && !bft_is_dropped());
            let repaired = DECIDED_TIP.borrow().clone().unwrap();
            assert_eq!(repaired.height, BftHeight64(1));
            assert_eq!(repaired.block_hash, block.blake3_hash());
            assert_eq!(repaired.certificate, valid);
            assert_eq!(
                repaired.final_snapshot,
                BftFinalSnapshot {
                    hash: snapshot,
                    height: Some(Height(1))
                }
            );
            assert_eq!(repaired.next_roster.len(), 1);
            assert_eq!(repaired.next_roster[0].pub_key, host_stakes(11)[0].0);
            assert_eq!(repaired.next_roster[0].stake, 11);
            let stored = f
                .writer
                .finalized_state
                .db
                .bft_decision(BftHeight(1))
                .unwrap();
            assert_eq!(stored.block.blake3_hash(), block.blake3_hash());
            assert_eq!(stored.fat_pointer, valid);
            let voters = BFT_CHAIN.read().unwrap().voting_rosters.clone();
            let sequence = f.writer.finalized_state.db.test_sequence_number();
            reload(&mut f);
            let restored = DECIDED_TIP.borrow().clone().unwrap();
            assert_eq!(decided_len(), 2);
            assert!(!bft_is_suspended() && !bft_is_dropped());
            assert_eq!(restored.block_hash, repaired.block_hash);
            assert_eq!(restored.certificate, repaired.certificate);
            assert_eq!(restored.final_snapshot, repaired.final_snapshot);
            assert_eq!(restored.next_voting, repaired.next_voting);
            assert_eq!(BFT_CHAIN.read().unwrap().voting_rosters, voters);
            assert_eq!(f.writer.finalized_state.db.test_sequence_number(), sequence);
            assert!(!has_tenderlink_task());
        },
    );
}

#[test]
fn external_rejection_keeps_the_verified_prefix() {
    isolated_host_test(
        "replay::external_rejection_keeps_the_verified_prefix",
        || {
            let _init = zebra_test::init();
            let mut f = HostFixture::new(1);
            f.genesis();
            f.aggregate(1, Some(host_stakes(10)));
            let valid = f.decision(1, 1);
            let mut mismatched = valid.clone();
            mismatched.1 = BFT_CHAIN.read().unwrap().fat_pointer_to_tip();
            let mut damaged = valid.clone();
            damaged.1 = self::damaged(&valid.1);
            let mut empty = valid.clone();
            empty.1.certificate = Certificate::EMPTY;
            let live = DECIDED_TIP.borrow().clone().unwrap();
            let sequence = f.writer.finalized_state.db.test_sequence_number();
            for source in [
                Source::Fetched,
                Source::Imported {
                    require_certificate: true,
                },
            ] {
                for bad in [&mismatched, &damaged, &empty] {
                    assert!(f.store(source, bad).is_err());
                    assert!(Arc::ptr_eq(DECIDED_TIP.borrow().as_ref().unwrap(), &live));
                    assert_eq!(f.writer.finalized_state.db.test_sequence_number(), sequence);
                    assert!(!bft_is_suspended() && !bft_is_dropped());
                }
            }
            assert!(matches!(
                f.store(Source::Fetched, &valid),
                Ok(Stored::Decided)
            ));
        },
    );
}

#[test]
fn a_mismatched_stored_certificate_cannot_restart_voting() {
    use crate::service::finalized_state::{
        bft::{BFT_BLOCK_BY_HEIGHT, BFT_FAT_POINTER_BY_HEIGHT},
        disk_format::RawBytes,
        TypedColumnFamily,
    };

    isolated_host_test(
        "replay::a_mismatched_stored_certificate_cannot_restart_voting",
        || {
            let _init = zebra_test::init();
            let mut f = HostFixture::new(2);
            f.genesis();
            f.aggregate(1, Some(host_stakes(11)));
            f.aggregate(2, Some(host_stakes(12)));
            let first = f.decision(1, 1);
            assert!(matches!(
                f.store(Source::Fetched, &first),
                Ok(Stored::Decided)
            ));
            let second = f.decision(2, 2);
            assert!(matches!(
                f.store(Source::Fetched, &second),
                Ok(Stored::Decided)
            ));
            for damage in [
                "mismatch",
                "signature",
                "headerless",
                "undecodable",
                "partial",
                "gap",
            ] {
                let db = &f.writer.finalized_state.db;
                let height = BftHeight(1);
                let cf = |column| {
                    TypedColumnFamily::<BftHeight, RawBytes>::new(db.db(), column)
                        .unwrap()
                        .new_batch_for_writing()
                };
                match damage {
                    "mismatch" => db.write_bft_decision(height, &first.0, &second.1).unwrap(),
                    "signature" => {
                        db.write_bft_decision(height, &first.0, &damaged(&first.1)).unwrap();
                    }
                    "headerless" => {
                        let mut block = first.0.clone();
                        block.headers.clear();
                        db.write_bft_decision(height, &block, &first.1).unwrap();
                    }
                    "undecodable" => cf(BFT_BLOCK_BY_HEIGHT)
                        .zs_insert(&height, &RawBytes::new_raw_bytes(vec![0]))
                        .write_batch()
                        .unwrap(),
                    "partial" | "gap" => {
                        cf(BFT_FAT_POINTER_BY_HEIGHT)
                            .zs_delete(&height)
                            .write_batch()
                            .unwrap();
                        if damage == "gap" {
                            cf(BFT_BLOCK_BY_HEIGHT)
                                .zs_delete(&height)
                                .write_batch()
                                .unwrap();
                        }
                    }
                    _ => unreachable!(),
                }
                *BFT_CHAIN.write().unwrap() = BftChain::new();
                DECIDED_TIP.send_replace(None);
                f.runner = BftRunner::new(
                    Some(test_bft_launch()),
                    &crate::Config::default(),
                    &f.read,
                    &mut f.writer,
                    f.runtime.handle().clone(),
                );
                assert_eq!(decided_len(), 1, "{damage}");
                f.runner.tick(&f.read, &mut f.writer);
                resume_if_reconstructed(&f.writer);
                assert!(bft_is_suspended() && !bft_is_dropped(), "{damage}");
                assert!(!has_tenderlink_task());
                // A different, correctly signed TFC must not rewrite the saved prefix.
                let other = f.decision(1, 2);
                let before = f.writer.finalized_state.db.test_sequence_number();
                assert!(f.store(Source::Fetched, &other).is_err());
                assert!(f
                    .store(
                        Source::Imported {
                            require_certificate: false
                        },
                        &first
                    )
                    .is_err());
                assert_eq!(f.writer.finalized_state.db.test_sequence_number(), before);
                assert!(matches!(
                    f.store(Source::Fetched, &first),
                    Ok(Stored::Decided)
                ));
                assert!(bft_is_suspended());
                assert_eq!(f.runner.feed_stored(&f.read, &mut f.writer), 1);
                assert_eq!(decided_len(), 3);
                assert!(!bft_is_suspended());
                assert_eq!(DECIDED_TIP.borrow().as_ref().unwrap().certificate, second.1);
            }
        },
    );
}
