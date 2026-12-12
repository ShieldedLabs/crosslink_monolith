<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Trailing Finality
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

TODO: Sources: [Design Overview §2](../crosslink-design-overview-20260914.md#section-2), [Design Overview §5](../crosslink-design-overview-20260914.md#section-5); [The Five Component Model](../concepts/five-component-model.md).

## Trailing finality certificates

TODO: Sources: [Design Overview §4](../crosslink-design-overview-20260914.md#section-4); `librustzcash/zcash_primitives/src/bft.rs`.

## Snapshots and confirmation depth

TODO: Sources: [Design Overview §4](../crosslink-design-overview-20260914.md#section-4); `FINALITY.md` §3.1.

## Validity of trailing finality certificates

TODO: Sources: [Design Overview §4](../crosslink-design-overview-20260914.md#section-4), [Design Overview §5](../crosslink-design-overview-20260914.md#section-5); `FINALITY.md` §3.4; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Validity of proof-of-work blocks

TODO: Sources: [Design Overview §4](../crosslink-design-overview-20260914.md#section-4), [Design Overview §5](../crosslink-design-overview-20260914.md#section-5); `FINALITY.md` §3.4; `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

## Finality

TODO: Sources: [Design Overview §10](../crosslink-design-overview-20260914.md#section-10); `FINALITY.md` §2, §3; `zebra-crosslink/zebra-state/src/new_network/fin.rs`.

## Ledger state

TODO: Sources: [Ledger State](../concepts/ledger-state.md); [Design Overview §10](../crosslink-design-overview-20260914.md#section-10).


# Rationale

TODO: Sources: [Consensus & Verifiability](../concepts/consensus-verifiability.md), [Security Properties](../concepts/security-properties.md); `FINALITY.md` §3.3.


# Deployment

TODO


# Reference Implementation

TODO


# Open Issues

TODO


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)
