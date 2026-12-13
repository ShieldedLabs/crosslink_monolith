<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Trailing Finality
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus / RPC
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

## Overview

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/02-one-paragraph-version.md`, `crosslink_book/src/crosslink-design-overview-20260914/05-mutual-reference.md`; `crosslink_book/src/concepts/five-component-model.md`.

## Trailing finality certificates

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/04-bft-side.md`; `librustzcash/zcash_primitives/src/bft.rs`.

### Snapshots and confirmation depth

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/04-bft-side.md`; `crosslink_book/src/FINALITY.md` §3.1.

### Finalizer keys and signatures

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/open-questions.md`; `librustzcash/components/zcash_protocol/src/bft.rs`; `tenderlink/src/lib.rs`.

### Validity of trailing finality certificates

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/04-bft-side.md`, `crosslink_book/src/crosslink-design-overview-20260914/05-mutual-reference.md`; `crosslink_book/src/FINALITY.md` §3.4; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Block format

### Fat pointer

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/03-proof-of-work-side.md`; `zebra-crosslink/zebra-chain/src/block/header.rs`.

### Block header encoding

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/03-proof-of-work-side.md`; `zebra-crosslink/zebra-chain/src/block/serialize.rs`.

### Proof-of-work input

TODO: Sources: `zebra-crosslink/zebra-chain/src/block/header.rs`.

### Block commitments

TODO: Sources: `zebra-crosslink/zebra-chain/src/block/commitment.rs`.

### Block hashes

TODO: Sources: `zebra-crosslink/zebra-chain/src/block/header.rs`.

### Validity of proof-of-work blocks

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/04-bft-side.md`, `crosslink_book/src/crosslink-design-overview-20260914/05-mutual-reference.md`; `crosslink_book/src/FINALITY.md` §3.4; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Fork choice

### Best chain

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/09-sticky-fork-choice.md`; `crosslink_book/src/FINALITY.md` §4; `crosslink_book/src/guides/finality-and-fork-choice.md`.

### Local finality

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/09-sticky-fork-choice.md`, `crosslink_book/src/crosslink-design-overview-20260914/10-kinds-of-finality.md`; `crosslink_book/src/FINALITY.md` §3.2; `zebra-crosslink/zebra-state/src/new_network/fin.rs`.

### Reorganization limit

TODO: Sources: `crosslink_book/src/FINALITY.md` §4.2; `zebra-crosslink/zebra-state/src/service/write.rs`.

### Conflicting trailing finality certificates

TODO: Sources: https://github.com/ShieldedLabs/crosslink_monolith/issues/537; `zebra-crosslink/zebra-state/src/new_network/bft.rs`, `zebra-crosslink/zebra-state/src/new_network.rs`.

## Finality

### BFT finality

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/10-kinds-of-finality.md`; `crosslink_book/src/FINALITY.md` §2, §3; `zebra-crosslink/zebra-state/src/new_network/fin.rs`.

### Ledger state

TODO: Sources: `crosslink_book/src/concepts/ledger-state.md`; `crosslink_book/src/crosslink-design-overview-20260914/10-kinds-of-finality.md`.

## Wallets and light clients

### Finality for wallets

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/10-kinds-of-finality.md`; `crosslink_book/src/FINALITY.md` §3.5, §7.2.

### Node RPC methods

TODO: Sources: `zebra-crosslink/zebra-rpc/src`.

### Light client protocol

TODO: Sources: `librustzcash/zcash_client_backend/proto/service.proto`.


# Rationale

TODO: Sources: `crosslink_book/src/concepts/consensus-verifiability.md`; `crosslink_book/src/concepts/security-properties.md`; `crosslink_book/src/FINALITY.md` §3.3.


# Deployment

## Network upgrade

TODO: Sources: `librustzcash/components/zcash_protocol/src/consensus.rs`; `zebra-crosslink/zebra-chain/src/parameters/network_upgrade.rs`.

## Activation stages

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/08-bootstrap-and-activation.md`; `librustzcash/zcash_primitives/src/bft.rs`.

## BFT genesis

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/08-bootstrap-and-activation.md`; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Parameters

TODO: Sources: `librustzcash/zcash_primitives/src/bft.rs`; `librustzcash/zcash_primitives/src/transaction/mod.rs`; `zebra-crosslink/zebra-chain/src/parameters/constants.rs`.


# Reference implementation

TODO


# Open issues

TODO


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)
