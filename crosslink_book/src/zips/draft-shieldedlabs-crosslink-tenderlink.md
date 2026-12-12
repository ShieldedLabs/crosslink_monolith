<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Tenderlink BFT Protocol
    Owners: Shielded Labs
    Status: Draft
    Category: Consensus / Network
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

## Rounds and steps

TODO: Sources: [Design Overview §6](../crosslink-design-overview-20260914.md#section-6); `TENDERLINK.md`; `tenderlink/src/lib.rs`.

## Proposer selection

TODO: Sources: `tenderlink/src/lib.rs`.

## Proposals

TODO: Sources: `TF_PROPOSAL_SIGS.md`; `tenderlink/src/lib.rs`.

## Votes

TODO: Sources: `librustzcash/zcash_primitives/src/bft.rs`; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Decision certificates

TODO: Sources: `tenderlink/src/lib.rs`; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Timeouts

TODO: Sources: `tenderlink/src/lib.rs`.

## Messages

TODO: Sources: `tenderlink/src/lib.rs`.

## Finalizer peer identity

TODO: Sources: `tenderlink/src/lib.rs`.

## Equivocation

TODO: Sources: `TENDERLINK.md`.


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
