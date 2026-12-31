# Network Protocol

Crosslink nodes talk to each other over STP, an encrypted transport over UDP in which each node is identified by a public key, and run NewNet on top of it. This page explains what NewNet carries and why it is built as it is. The message formats and what a node owes a peer that sends one are in the [Network Protocol ZIP](../zips/draft-shieldedlabs-crosslink-networking.md).

## Why Crosslink needs its own protocol

Crosslink adds a second chain, the chain of TFCs, to Zcash's block chain, and a second kind of node, the finalizer, whose votes must reach each other within seconds. The Zcash peer-to-peer protocol was built for one chain in which every block has one parent, so a suffix that connects to a known ancestor is enough to validate everything in it. It has no message for a vote, a decided TFC or a node's proof that it holds a finalizer key, and it runs over TCP, which suits long transfers and suits neither short, frequent messages nor nodes that must find each other across firewalls.

With two chains, each needs the other to make progress. A decided TFC names proof-of-work blocks, and blocks carry certificates that change the state a TFC is checked against. A node that is far behind needs to catch up on both chains, and to know which of its peers' claims about their chains are worth following. Syncing quickly is part of security, because a node that stays behind cannot judge confirmation depth.

NewNet gives Crosslink nodes a transport and a message set designed for both chains. The Network Protocol ZIP is what a second implementation needs to interoperate: the bytes of each message and what the receiver checks. How often a node sends a message, how many peers it keeps and how much it caches are the node's own policy.

## The transport

Nodes use STP: connections open with a Noise handshake, after which each side knows the other's key and both hold the same handshake hash. STP carries unordered, best-effort messages, with forward error correction and congestion control, and a node uses one endpoint, one key and one port for all its protocols. It gives each connection three channels: live BFT messages, small control messages, and bulk data such as blocks. A connection's bandwidth is shared between its busy channels, so a vote never waits behind a block, which matters because a vote that arrives late is of no use. Encryption and authentication belong to the transport, so the key a finalizer proves is bound to the connection.

Every message starts with a byte that selects its family: the base protocol, which does not depend on BFT, Crosslink's extensions to it, or the BFT family. A node ignores a message whose type it does not know, so a node that runs only the base protocol ignores what it does not need, and a node can tell a message of a later version from a malformed one.

## Finding peers

A node starts from configured initial peers and learns more from the address lists that nodes exchange. An address is only a hint: it may be false, and a connection counts as one to a key only if the handshake shows that key. A node behind a firewall asks a peer that is connected to its target to arrange a hole punch, so that both sides send to each other and the connection opens.

A finalizer is found like any other peer. A peer is known to be a given finalizer only after it proves, on the connection, that it holds that finalizer's voting key.

## Relaying blocks and transactions

Relay is by pull. A node tells its peers what it holds, and a peer asks for what it lacks. A peer never receives a block or transaction it already has, and a node never accepts more than it asked for. The status a node sends for blocks lists the blocks near its tip including competing branches, because Crosslink's fork choice depends on which branches exist. A node that is far behind a peer is sent a window of the peer's best chain, just past the last block they share, and the next window as it advances. Everything a status lists is a claim: a node validates a block fully before it relays it and drops a peer that sends an invalid one.

## Syncing the chain of TFCs

A decided TFC travels as data, together with its fat pointer. A node that is catching up asks for ranges of decided heights and checks each one itself against the voting roster of that height, so it trusts no peer and need not join the BFT protocol to follow the chain. Fetching ranges lets it catch up as fast as the blocks that cite the TFCs, rather than one height per round trip of the BFT protocol. A decided height is data, and a node that receives one does not vote on it.

The finalizers' signatures are large, and a joining node can do without the old ones. Nodes keep a running proof that a quorum signed every fat pointer so far, and extend it with each one that follows. There is one such proof for the chain of TFCs and one for the fat pointers in final blocks. Each stays at a few hundred kilobytes however long the chain grows. A joining node downloads every TFC and every block, works out from its own copy of the chains what the proof has to say about each fat pointer, and checks that it says so. The proofs cover signatures alone, so the node still validates each block in full.

A proof is always a little behind the tip, because it takes time to make. A joining node downloads the last few fat pointers with their signatures. The rules are in [Proofs of certificates](../zips/draft-shieldedlabs-crosslink-networking.md#proofs-of-certificates).

<details>
<summary>Alternatives and questions: proofs of certificates</summary>

- **What if the proof system has a fault?** A false proof could mislead a joining node about which fat pointers a quorum signed. Consensus rules do not depend on proofs, so a node that checked the signatures itself is unaffected.
- **Why two proofs?** A miner chooses which signers a block names, so a block and the next TFC can carry different fat pointers for one TFC.
- **What if nobody makes proofs?** After a short wait a joining node asks for the signatures, and syncs with those.

</details>

## Choosing whom to follow

A node that believes the peer with the highest claimed tip downloads forever from one that lies. A node therefore asks a peer to prove the total work of the chain it claims. Every block header commits to the root of a history tree of the blocks before it, and every node of the tree carries the total work beneath it, so the peer can show a sample of blocks at offsets into the work, each with the path that joins it to the root. The offsets come from a hash of the chain's tip and the work it claims, so the peer cannot choose them, and one proof convinces everyone who reads it. A chain of which less than half the work after its fork point was mined passes with probability at most $2^{-80}$ for each tip its maker mines, and the node never downloads the chain to find out.

The proof only chooses where block downloads start and tells a node whether it is too far behind its peers to mine. A proven lead keeps a node from mining only while blocks of the proven chain keep arriving. A proof never makes a block valid, because every block is validated fully when it arrives, and a peer whose proof or blocks do not verify is dropped. It checks difficulty adjustment in part: no block shown may carry much more work than the blocks just before it, which stops a miner from staking everything on one lucky block of enormous difficulty. Checking the exact target needs the times and targets of the blocks before each sample, which roughly triples a proof and buys little, since a forged proof only delays a node's downloads from honest peers until the honest chain outgrows the claim, and its mining for as long as one block may take to download. A node does not download from a peer that proves a chain conflicting with its own finalized chain, even a heavier one.

The same samples help a node that syncs from nothing against a long-range attack, in which someone who holds the old keys of finalizers that have since withdrawn signs a second chain of TFCs from an old height. Old keys can be bought or stolen, but work has to be done again, so as long as one peer serves the honest chain, a forger must also show about as much work as that chain has.

Combined with a recursive zero-knowledge proof of the finalizers' signatures, the samples make a compact bundle which shows that a majority of the hash power and a majority of the stake approve of a particular proof-of-work chain and chain of TFCs. A slim node, which keeps little of either chain, could start from such a bundle, and a fully validating node may have uses for it too. The bundle is still to be specified, under [Proof of both chains](../zips/draft-shieldedlabs-crosslink-finality.md#proof-of-both-chains) in the Trailing Finality ZIP.

<details>
<summary>Alternatives and questions: proofs of chain work</summary>

- **Why not ask every peer and follow the majority?** Peers are cheap to create, so an attacker can be most of them. Work is costly to forge, so one honest peer is enough to expose a chain with less of it.
- **Why not download all the headers and add up their work?** That works, but the headers of a long chain are a large download from a peer that has shown nothing yet. A few hundred samples settle which peers are worth it.
- **Why so many samples?** A node that picks the offsets itself gives its peer one chance to guess them, and a few dozen are enough. With offsets fixed by a hash, a forger can try many tips in private until the offsets suit it, so each try has to be hopeless. In return a proof is a single message, and a node builds it once for all its peers.
- **Does this stop every long-range attack?** It does not. Two chains of TFCs over the same proof-of-work chain show the same work, and a node whose every peer is hostile sees only the forger's chain. The issue [Long-range attack mitigation](https://github.com/ShieldedLabs/crosslink_monolith/issues/542) tracks these cases.
- **Would the bundle replace validation?** A full node still validates every block. The bundle would tell it which chain to validate first.

</details>

## BFT messages and finalizer identity

A finalizer's votes, proposals and statuses travel as BFT-family messages, specified in the [BFT Protocol ZIP](../zips/draft-shieldedlabs-crosslink-bft-protocol.md#wire-encoding) and explained in [BFT Protocol](./bft-protocol.md). A proposal is at most about a megabyte, a few hundred times the size of a vote. It travels whole inside one frame on the bulk channel, so the receiver checks its hash once, and the proposer signs only its header, so a receiver can tell who proposed before reading the body.

To show that it holds a voting key, a finalizer signs the connection's handshake hash and sends the signature in a hello. A signature over a fresh handshake hash cannot be replayed on another connection and ties the voting key to the transport key of the connection. A receiver keeps at most one connection for each seat of the voting roster, and ignores every BFT message from a connection that has not proved a seat. The cost is a privacy one: the proof links the address of a connection to the voting key, for every peer of the connection, so a finalizer that wants its address hidden connects through a relay it controls.

A status that tells a peer where a finalizer is in the protocol is only a hint. A peer that sees one sends the single frame the finalizer lacks, and a false status costs the sender bandwidth and the receiver nothing, since every vote and certificate in a frame is checked on its own.

BFT messages start once a node's best chain reaches the height whose stake selects the first roster (see [Activation](./trailing-finality/activation.md)). Before that, a node sends base-family messages only.

## Coexistence with Zcash's protocol

NewNet carries only what Crosslink nodes understand. The blocks and transactions it carries are Zcash's, and what a node receives is validated by Zcash's rules unchanged. Whether NewNet replaces the Zcash peer-to-peer protocol on Mainnet or the two run side by side is open (see the ZIP's [coexistence section](../zips/draft-shieldedlabs-crosslink-networking.md#coexistence-with-the-zcash-peer-to-peer-protocol)).

## What is open

The wire specification of STP is to be cited, and whether it becomes a ZIP of its own is open. How nodes limit what they reveal about their mempool to peers they do not know is open. The encodings of voting keys and signatures under post-quantum keys, and the Mainnet limits, are not yet specified. The ZIP's TODO lines list them.
