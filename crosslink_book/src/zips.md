# Specification

<div class="draft-bar"><strong><span class="yellow">Unofficial drafts.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not proposals.</span></strong></div>
<div class="draft-notice">
<p>These pages are written and rewritten automatically, largely by AI coding agents, as Crosslink develops. They change often, many sections are still empty, and what is written may be incomplete, out of date or wrong. None of them has been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and none is an official statement or commitment by Shielded Labs. Do not rely on them.</p>
</div>

Crosslink is specified by five ZIPs, one part of the protocol each, in the form of the
[zcash/zips](https://github.com/zcash/zips) repository. Where the [Design](design.md) part
explains and the [Analysis](analysis.md) part argues, these pages are the rules: they say what
an independent implementation must do to agree with every other. They win any disagreement with
the rest of this book. The [Glossary](glossary.md) lists their terms, and
[Writing the ZIPs](editing/zips.md) says how they are written and kept current.

Each Design chapter explains the ZIP of the same name. The division of the protocol among the
ZIPs may change as the drafts develop.

| ZIP | Category | Specifies |
|---|---|---|
| [Crosslink: Trailing Finality](zips/draft-shieldedlabs-crosslink-finality.md) | Consensus / RPC | Trailing finality certificates and finalizer signatures, the fat pointer and block format, fork choice, what is final and what wallets see of it, and the upgrade that activates Crosslink. |
| [Crosslink: Bounded Tendermint](zips/draft-shieldedlabs-crosslink-bounded-tendermint.md) | Consensus | The BFT protocol, Tendermint, that finalizers run to decide each trailing finality certificate. |
| [Crosslink: Staking](zips/draft-shieldedlabs-crosslink-staking.md) | Consensus / Wallet | Finalizers, rosters, delegation bonds and their keys, the staking actions that change them, and rewards. |
| [Crosslink: Slash Forks](zips/draft-shieldedlabs-crosslink-slash-forks.md) | Consensus | Slash forks: the hard forks users adopt to terminate finalizers and burn the bonds delegated to them, and how votes and trailing finality certificates carry them. |
| [Crosslink: Network Protocol](zips/draft-shieldedlabs-crosslink-networking.md) | Network | The Shielded Transport Protocol, and the messages nodes and finalizers exchange over it, BFT messages included. |
