<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Bounded Tendermint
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

## Overview

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/06-bft-implementation.md`; `TENDERLINK.md`; [tenderlink/formal/README.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/formal/README.md) on the bounded_tenderlink branch.

## Rounds and steps

TODO: Sources: `crosslink_book/src/crosslink-design-overview-20260914/06-bft-implementation.md`; `TENDERLINK.md`; [tenderlink/src/d28.rs](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/src/d28.rs) on the bounded_tenderlink branch.

## Proposer selection

TODO: Sources: `tenderlink/src/lib.rs`; [tenderlink/src/d28.rs](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/src/d28.rs) on the bounded_tenderlink branch.

## Proposals

TODO: Sources: `TF_PROPOSAL_SIGS.md`; [tenderlink/src/d28.rs](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/src/d28.rs) on the bounded_tenderlink branch.

## Validity of proposed values

TODO: Sources: [tenderlink/formal/README.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/formal/README.md) and [tenderlink/D28-PROOF.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/D28-PROOF.md) on the bounded_tenderlink branch.

## Votes

TODO: Sources: `librustzcash/zcash_primitives/src/bft.rs`; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Decisions

TODO: Sources: `zebra-crosslink/zebra-state/src/new_network/bft.rs`; [tenderlink/src/d28.rs](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/src/d28.rs) on the bounded_tenderlink branch.

## Timeouts

TODO: Sources: [tenderlink/src/d28.rs](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/src/d28.rs) on the bounded_tenderlink branch.

## Bounded state

TODO: Sources: [tenderlink/D28-PROOF.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/D28-PROOF.md) and [tenderlink/formal/ASSUMPTIONS.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/formal/ASSUMPTIONS.md) on the bounded_tenderlink branch.

## Persistence before signing

TODO: Sources: [tenderlink/formal/DURABILITY.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/formal/DURABILITY.md) on the bounded_tenderlink branch.

## Delivery requirements

TODO: Sources: [tenderlink/D28-PROOF.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/D28-PROOF.md) on the bounded_tenderlink branch.

## Equivocation

TODO: Sources: `TENDERLINK.md`.


# Rationale

TODO: Sources: [tenderlink/formal/ASSUMPTIONS.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/formal/ASSUMPTIONS.md) and [tenderlink/D28-PROOF.md](https://github.com/ShieldedLabs/crosslink_monolith/blob/bounded_tenderlink/tenderlink/D28-PROOF.md) on the bounded_tenderlink branch.


# Deployment

TODO


# Reference implementation

TODO


# Open issues

TODO


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)
