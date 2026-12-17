# Introduction

Crosslink is Shielded Labs' design for adding finality to [Zcash](https://z.cash/). A second chain, decided by stake-weighted finalizers, finalizes blocks of the proof-of-work chain, and nodes never follow a chain that excludes a block they have finalized. Proof of work keeps ordering transactions and issuing the coin.

This book describes the design. It has four parts, which read in order.

- **Introduction** says what Crosslink must achieve: [Goals and Scope](introduction/goals-and-scope.md), the [Security Properties](introduction/security-properties.md) it is judged by, and the whole design in a page, [Crosslink in Brief](introduction/crosslink-in-brief.md).
- **[Design](design.md)** explains how each part of the protocol works and why, with examples. It has one chapter for each ZIP and states rules informally.
- **[Specification](zips.md)** is the ZIPs: the five drafts that define the protocol exactly. Where the Design and a ZIP differ, the ZIP is right.
- **[Analysis](analysis.md)** argues about the design: its security and its incentives.

The [Guides](guides/tour.md) draw the main ideas, and the [Glossary](glossary.md) defines every term once.

## Status

Crosslink is a draft design with a running test network. The ZIPs are drafts: none has been submitted to the Zcash ZIP process, and nothing here implies that Zcash will adopt or deploy Crosslink. Follow the project and join the test network through the [Shielded Labs Crosslink site](https://shieldedlabs.net/crosslink/); its [roadmap](https://shieldedlabs.net/roadmap/) tracks deliverables and progress.
