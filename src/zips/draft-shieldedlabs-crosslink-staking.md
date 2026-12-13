<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Staking
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus / Wallet
    Created: 2026-12-12
    License: MIT


# Terminology

The key words "MUST", "MUST NOT", "SHOULD", "SHOULD NOT" and "MAY" in this document are to be
interpreted as described in BCP 14 [^BCP14] when, and only when, they appear in all capitals.

TODO


# Abstract

TODO


# Motivation

TODO


# Privacy Implications

TODO


# Requirements

TODO


# Non-requirements

TODO


# Specification

## Finalizers

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/11-finalizers-and-rosters.md`; `crosslink_book/src/concepts/ledger-state.md`.

## Rosters

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/11-finalizers-and-rosters.md`; `crosslink_book/src/concepts/ledger-state.md`; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Bonds

### Delegation bonds

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/12-delegation-bonds.md`; `crosslink_book/src/spec/bond-actions-and-states.md`.

### Bond states

TODO: Sources: `crosslink_book/src/spec/bond-actions-and-states.md`; `zebra-crosslink/zebra-state/src/service/check/delegation.rs`.

### Bond keys

TODO: Sources: `librustzcash/zcash_keys/src/keys/bond.rs`.

## Staking actions

TODO: Sources: `crosslink_book/src/spec/bond-actions-and-states.md`; `crosslink_book/src/crosslink-design-overview-20260914/12-delegation-bonds.md`; `zebra-crosslink/zebra-consensus/src/transaction.rs`; `zebra-crosslink/zebra-state/src/service/check/delegation.rs`.

### Transaction encoding

TODO: Sources: `librustzcash/zcash_primitives/src/transaction/mod.rs`.

### Transaction digests

TODO: Sources: `librustzcash/zcash_primitives/src/transaction/txid.rs`; `librustzcash/zcash_primitives/src/transaction/sighash_vcrosslink.rs`.

### Staking days

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/13-staking-days.md`; `librustzcash/zcash_primitives/src/transaction/mod.rs`.

### Withdrawal finality

TODO: Sources: `STAKING_AUDIT.md`; `zebra-crosslink/zebra-state/src/service/check/delegation.rs`.

### Fees

TODO: Sources: ZIP 317 [^zip-0317].

## Rewards

### Issuance split

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/14-rewards.md`; `crosslink_book/src/spec/rewards-distribution.md`; `zebra-crosslink/zebra-chain/src/parameters/network/subsidy.rs`.

### Distribution to bonds

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/14-rewards.md`; `zebra-crosslink/zebra-state/src/service.rs`.

### Finalizer commission

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/14-rewards.md`; `zebra-crosslink/zebra-state/src/service.rs`.

### Finalizer lockboxes

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/14-rewards.md`; `zebra-crosslink/zebra-state/src/service.rs`.

### Accounting

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/15-accounting.md`.

## Slashing

### Slash forks

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/16-social-slashing.md`; `zebra-crosslink/zebra-chain/src/parameters/slashfork.rs`.

### Burning bonds

TODO: Sources: `STAKING_AUDIT.md`; `zebra-crosslink/zebra-state/src/service/finalized_state/zebra_db/slashing.rs`.

### Slash forks in trailing finality certificates

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/16-social-slashing.md`; `librustzcash/zcash_primitives/src/bft.rs`.

### Triggering a slash

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/16-social-slashing.md`.

## Staking from wallets

TODO: Sources: `librustzcash/zcash_keys/src/keys/bond.rs`; `zebra-crosslink/zebra-rpc/src`.


# Rationale

TODO: Sources: `crosslink_book/src/concepts/incentives-model.md`; `crosslink_book/src/concepts/incentive-estimates.md`; `crosslink_book/src/concepts/finality-and-incentives.md`; `crosslink_book/src/concepts/penalty-for-failure-to-defend.md`; `crosslink_book/src/concepts/user-led-emergency-hardforks.md`.


# Deployment

TODO


# Reference implementation

TODO


# Open issues

TODO


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)

[^zip-0317]: [ZIP 317: Proportional Transfer Fee Mechanism](https://zips.z.cash/zip-0317)
