# ZIP Drafts (Work in Progress)

<div class="draft-bar"><strong><span class="yellow">Unofficial drafts.</span> <span class="red">WORK IN PROGRESS.</span> <span class="yellow">Not proposals.</span></strong></div>
<div class="draft-notice">
<p>These pages are written and rewritten automatically, largely by AI coding agents, as Crosslink develops. They change often, many sections are still empty, and what is written may be incomplete, out of date or wrong. None of them has been submitted to the Zcash ZIP process or reviewed by the ZIP Editors, and none is an official statement or commitment by Shielded Labs. Do not rely on them.</p>
</div>

These drafts specify Crosslink, one part of the protocol each, in the form of the
[zcash/zips](https://github.com/zcash/zips) repository. [Writing the ZIPs](./editing/zips.md)
says how they are written and kept current, and the [Glossary](./glossary.md) lists their terms.

| ZIP | Category | Specifies |
|---|---|---|
| [Crosslink: Trailing Finality](./zips/draft-shieldedlabs-crosslink-finality.md) | Consensus | Trailing finality certificates, snapshots, the validity rules joining the two chains, and what is final. |
| [Crosslink: Block Format](./zips/draft-shieldedlabs-crosslink-block-format.md) | Consensus | Where the fat pointer sits in a proof-of-work block, its encoding, and how it enters the block's hashes and commitments. |
| [Crosslink: Fork Choice](./zips/draft-shieldedlabs-crosslink-fork-choice.md) | Consensus | How a node picks its best chain, and its locally final block. |
| [Crosslink: Tenderlink BFT Protocol](./zips/draft-shieldedlabs-crosslink-tenderlink.md) | Consensus / Network | The BFT protocol finalizers run to decide each trailing finality certificate. |
| [Crosslink: Finalizer and Bond Keys](./zips/draft-shieldedlabs-crosslink-keys.md) | Consensus / Wallet | The signature schemes, keys and key encodings of finalizers and bonds, and every message they sign. |
| [Crosslink: Staking](./zips/draft-shieldedlabs-crosslink-staking.md) | Consensus | Finalizers, delegation bonds, the staking actions that change them, and how stake selects the roster. |
| [Crosslink: Issuance and Staking Rewards](./zips/draft-shieldedlabs-crosslink-rewards.md) | Consensus | How block issuance is split between miners and stake, and how the stake's share reaches bonds and finalizers. |
| [Crosslink: Social Slashing](./zips/draft-shieldedlabs-crosslink-slashing.md) | Consensus | How users fork out misbehaving finalizers and burn the bonds delegated to them. |
| [Crosslink: Network Protocol](./zips/draft-shieldedlabs-crosslink-networking.md) | Network | The Shielded Transport Protocol and the messages nodes and finalizers exchange over it. |
| [Crosslink: Wallets and Light Clients](./zips/draft-shieldedlabs-crosslink-wallets.md) | RPC / Wallet | What wallets, light clients and other node clients see of finality and staking, and how they act on it. |
| [Deployment of Crosslink](./zips/draft-shieldedlabs-crosslink-deployment.md) | Consensus | The network upgrade that activates Crosslink, its activation stages, and each network's parameters. |
