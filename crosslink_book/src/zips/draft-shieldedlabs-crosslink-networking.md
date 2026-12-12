<div class="draft-bar"><strong><span class="yellow">Unofficial draft.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not a proposal.</span></strong></div>
<div class="draft-notice">
<p>This page is written and rewritten automatically, largely by AI coding agents, as Crosslink develops. It changes often and may be incomplete, out of date or wrong. It has not been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and it is not an official statement or commitment by Shielded Labs. Do not rely on it.</p>
</div>

    ZIP: Unassigned
    Title: Crosslink: Network Protocol
    Owners: Shielded Labs
    Status: Draft
    Category: Network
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

## Transport

TODO: Sources: [Design Overview §7](../crosslink-design-overview-20260914.md#section-7); `PROTOCOL.md` in shielded_transport_pigeon; `tenderlink/src/transport.rs`.

## Peer addresses and discovery

TODO: Sources: `zebra-crosslink/zebra-state/src/new_network.rs`; `tenderlink/src/lib.rs`.

## Handshake and capabilities

TODO: Sources: `zebra-crosslink/zebra-state/src/new_network.rs`.

## Block and transaction relay

TODO: Sources: `zebra-crosslink/zebra-state/src/new_network.rs`.

## BFT chain sync

TODO: Sources: `zebra-crosslink/zebra-state/src/new_network/bft_sync.rs`.

## Coexistence with the Zcash peer-to-peer protocol

TODO: Sources: [Design Overview §7](../crosslink-design-overview-20260914.md#section-7).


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
