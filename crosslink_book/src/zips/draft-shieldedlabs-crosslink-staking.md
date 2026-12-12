<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Staking
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus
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

TODO: Sources: [Design Overview §11](../crosslink-design-overview-20260914.md#section-11); [Ledger State](../concepts/ledger-state.md).

## Delegation bonds

TODO: Sources: [Design Overview §12](../crosslink-design-overview-20260914.md#section-12); [Bond Actions and States](../spec/bond-actions-and-states.md).

## Bond states

TODO: Sources: [Bond Actions and States](../spec/bond-actions-and-states.md); `zebra-crosslink/zebra-state/src/service/check/delegation.rs`.

## Staking actions

TODO: Sources: [Bond Actions and States](../spec/bond-actions-and-states.md); [Design Overview §12](../crosslink-design-overview-20260914.md#section-12); `zebra-crosslink/zebra-consensus/src/transaction.rs`; `zebra-crosslink/zebra-state/src/service/check/delegation.rs`.

## Transaction encoding

TODO: Sources: `librustzcash/zcash_primitives/src/transaction/mod.rs`.

## Transaction digests

TODO: Sources: `librustzcash/zcash_primitives/src/transaction/txid.rs`; `librustzcash/zcash_primitives/src/transaction/sighash_vcrosslink.rs`.

## Staking days

TODO: Sources: [Design Overview §13](../crosslink-design-overview-20260914.md#section-13); `librustzcash/zcash_primitives/src/transaction/mod.rs`.

## Withdrawal finality

TODO: Sources: `STAKING_AUDIT.md`; `zebra-crosslink/zebra-state/src/service/check/delegation.rs`.

## Rosters

TODO: Sources: [Design Overview §11](../crosslink-design-overview-20260914.md#section-11); [Ledger State](../concepts/ledger-state.md); `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Fees

TODO: Sources: ZIP 317, <https://zips.z.cash/zip-0317>.


# Rationale

TODO


# Deployment

TODO


# Reference Implementation

TODO


# Open Issues

TODO


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)
