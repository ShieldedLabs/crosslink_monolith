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

The key words "MUST", "MUST NOT", "SHOULD", "SHOULD NOT", and "MAY" in this document are to be
interpreted as described in BCP 14 [^BCP14] when, and only when, they appear in all capitals.

The term "network upgrade" in this document is to be interpreted as described in ZIP 200.
[^zip-0200]

The character § is used when referring to sections of the Zcash Protocol Specification. [^protocol]

The terms "Mainnet" and "Testnet" are to be interpreted as described in § 3.12 ‘Mainnet and
Testnet’. [^protocol-networks]

The term "Crosslink test network" in this document is to be interpreted as defined in Crosslink:
Trailing Finality. [^crosslink-finality]

The terms "trailing finality certificate (TFC)", "BFT height", "fat pointer" and "snapshot" in this
document are to be interpreted as defined in Crosslink: Trailing Finality. [^crosslink-finality]

The terms "finalizer" and "voting roster" in this document are to be interpreted as defined in
Crosslink: Staking. [^crosslink-staking]

The terms "round" and "step", of which the prevote and the precommit are two, in this document are
to be interpreted as defined in Crosslink: BFT Protocol. [^crosslink-bft-protocol]

STP
: The Shielded Transport Protocol: an encrypted, authenticated transport over UDP between nodes that
  are identified by public keys.

NewNet
: The peer-to-peer protocol that Crosslink nodes run on top of STP. It relays blocks and
  transactions, syncs decided TFCs, proves the work of chains, and carries the messages of the BFT
  protocol.

Peer
: A node with which a node holds an STP connection.

Channel
: One of the independent send queues of an STP connection: one for live BFT messages, one for small
  control messages, and one for bulk data (blocks, decided TFCs, proofs and BFT frames that carry a
  proposal).

Base family, BFT family
: The two families of NewNet messages, told apart by the highest bit of a message's first byte. The
  base family carries everything that does not depend on the BFT protocol, and Crosslink's
  extensions to it. The BFT family carries the messages of the finalizers' protocol.

Hello
: The base-family message a node sends once on each connection to tell its protocol version and
  capabilities. It is not the finalizer hello.

Capability
: A bit of the hello's capability set, with which a node says it answers a kind of request.

Finalizer hello
: The BFT-family message by which a node shows a peer that it holds a voting key, bound to the
  connection by a signature over the connection's handshake hash.

BFT status
: A BFT-family message that tells a peer where the sender is in the BFT protocol: its BFT height,
  round and step, and what it holds of the round.

BFT frame
: A BFT-family message that carries votes, and with them a proposal, certificates or both.

Proof of chain work
: A sample of a chain's blocks, with the paths that tie each to the history tree roots in a tip's
  header, from which a peer's claim about the total work of its chain is checked.

Precommit quorum
: For a TFC, valid precommits for it in one round by members of the voting roster of its BFT height
  that together hold more than two thirds of the roster's stake. A fat pointer names the signers of
  one in its bitmap, and carries their signatures.

Certificate proof
: A proof that each fat pointer of a list has a precommit quorum by exactly the signers its bitmap
  names. It has about the same size whatever the length of the list, and is checked without any of
  the signatures.


# Abstract

Crosslink nodes talk to each other over STP, an encrypted and authenticated transport over UDP in
which each node is identified by a public key, and run NewNet on top of it. This ZIP specifies
NewNet: the byte encoding of each message and what a node answers to it. Nodes relay blocks and
transactions by pull: a node tells its peers what it holds, and a peer asks for what it lacks. A
node that is far behind syncs decided trailing finality certificates in ranges, and can take one
proof for a whole chain of them in place of the finalizers' signatures. It checks a peer's
claim about the total work of its chain by sampling the chain's history trees, without downloading
the chain. Finalizers exchange the messages of the BFT protocol on a channel that transfers of
blocks cannot delay. A node that holds a voting key proves it to each peer by signing the
connection's handshake hash, so that the proof cannot be replayed on another connection. The ZIP
also fixes the bounds that let a receiver refuse a message before it allocates, and which messages a
receiver ignores. A node that does not understand a message of a later version can tell it from a
malformed one. The main privacy consequence is that a finalizer's proof links the address of its
connection to its voting key, for every peer of the connection.


# Motivation

The Crosslink protocol adds a second chain, the chain of TFCs, to Zcash's block chain, and a second
kind of node, the finalizer, whose votes must reach each other within seconds. The Zcash
peer-to-peer protocol has no message for a vote, a decided TFC or a node's proof of its finalizer
key, and runs over TCP, which is unsuited to short, frequent messages between nodes that must find
each other across firewalls. NewNet gives Crosslink nodes a transport and a message set designed for
both chains.

A node that is far behind needs to catch up on two chains, and to know which of its peers' claims
about their chains are worth following. A finalizer needs to be reached by its key, without
publishing its address to everyone, and a peer that says it is a finalizer needs to prove it.

A second independent implementation of Crosslink needs this ZIP to interoperate: it fixes the bytes
of each message, what a node owes a peer that sends it, and what the receiver checks. It does not
fix how often a node sends a message, how many peers it keeps or how much it caches; those are the
node's own policy.


# Privacy Implications

A connection between two nodes is encrypted, but the fact of the connection, its timing and its
volume are visible to the network. A node's transport address is told to its peers, who may pass it
on. A finalizer hello tells every peer of the connection which voting key the node holds, so anyone
who connects to a finalizer's address can link the address to the key.

A node announces the identifiers of the transactions in its mempool to its peers, as Zcash nodes do,
and a node that answers a request for its whole mempool tells the requester everything in it.

A proof of chain work reveals only headers, which are public. A certificate proof and its lines are
computed from public data: votes, signatures and voting rosters.

TODO: How do nodes limit what they reveal about their mempool to peers they do not know?


# Requirements

- Messages between nodes are encrypted and authenticated, and a node is known to its peers by a key.
- Votes of the BFT protocol are never delayed by a transfer of blocks or of decided TFCs.
- A node can learn the addresses of the finalizers of the current voting roster and connect to them.
- A node that is far behind can fetch blocks and decided TFCs from peers it does not trust, and
  checks them fully on arrival.
- The size of every message, and the count in every list, is bounded by a number the receiver knows
  before it allocates.
- A node that does not understand a message of a later version can tell it from a malformed one.


# Non-requirements

- Hiding the existence of a connection from an observer of the network.
- Delivery: the transport is best-effort, and each protocol above it resends what it needs.
- Anonymity of finalizers.
- Fairness between peers, rate limits, connection counts and the like: these are node policy.


# Specification

## Transport

Nodes talk over STP, an encrypted, authenticated transport over UDP between nodes identified by
public keys, specified by its own wire protocol. A connection starts with a handshake of the Noise
IK pattern with X25519, ChaCha20-Poly1305 and BLAKE2b [^Noise], after which each side knows the
other's key and both hold the same 64-byte handshake hash. STP carries unordered, best-effort
messages, with forward error correction and packet-rate congestion control. A node uses one STP
endpoint, one key and one port for all of its protocols.

A message sent over STP is at most $\mathsf{MAX\_MESSAGE\_SIZE}$ bytes. A receiver MUST refuse a
larger one. All integers in NewNet messages are unsigned and little-endian unless a table says
otherwise.

STP gives each connection three channels: live BFT messages, small control messages (status and
requests), and bulk data (blocks, decided TFCs, proofs, signatures and BFT frames that carry a
proposal). A connection's bandwidth is shared between its busy channels so that a vote does not wait
behind a block. A node MAY cap the rate of the bulk channel; it MUST NOT delay the live channel for
the others. A receiver cannot tell which channel a message came on, so what a message is depends on
its first byte alone.

TODO: Cite the STP wire specification.

TODO: Is STP's specification to become a ZIP of its own?

### Network identifier

TODO: The identifier in the handshake that keeps nodes of different networks from connecting. Code:
`application_id` in `tenderlink/src/transport.rs`.

## Message types

The first byte of every message selects its family. If its highest bit is 0, the message is a
base-family message and the byte is its message type; if 1, the message is in the BFT family and the
byte is its tag (see [BFT messages](#bft-messages)). A node MUST ignore a message whose type or tag
it does not know. Types 0x00 to 0x3F are the base protocol, which does not depend on the BFT
protocol. Types 0x40 to 0x7F are Crosslink's extensions to it, which a node that does not run BFT
ignores.

| Type | Name | Channel | Meaning |
|---|---|---|---|
| 0x01 | Chain status | control | A node's near-tip chains of blocks. |
| 0x02 | Block chunk | bulk | A block, or the rest of one. |
| 0x03 | Block request | control | Asks for a block by hash, or by height. |
| 0x04 | Peer address list | control | Addresses of peers the sender knows. |
| 0x05 | Want hole punch | control | Asks a peer to relay a request to connect. |
| 0x06 | Try hole punch | control | Tells a node to connect to the sender of a want. |
| 0x07 | Hello | control | Protocol version and capabilities. |
| 0x08 | Transaction status | control | Identifiers and sizes of transactions in the mempool. |
| 0x09 | Transaction request | control | Asks for transactions by identifier. |
| 0x0A | Transactions | bulk | Transactions. |
| 0x0B | Mempool request | control | Asks for a peer's whole mempool listing. |
| 0x40 | Decided length | control | How many heights of TFCs the sender has decided. |
| 0x41 | BFT request | control | Asks for a range of decided heights. |
| 0x42 | BFT decisions | bulk | Decided heights, each with its TFC and fat pointer. |
| 0x43 | Tip request | control | Asks for a peer's claim about its chain's work. |
| 0x44 | Tip | control | The claim. |
| 0x45 | Proof request | control | Asks for samples of the claimed chain. |
| 0x46 | Proof | bulk | The samples. |
| 0x47 | Certificate proof request | control | Asks for a peer's certificate proof of one list of fat pointers. |
| 0x48 | Certificate proof | bulk | The proof, with what commits to the list it proves. |
| 0x49 | BFT request without signatures | control | Asks for a range of decided heights without signatures. |
| 0x4A | BFT decisions without signatures | bulk | Decided heights, each fat pointer without its signatures. |
| 0x4B | Signatures request | control | Asks for the signatures of certificates, by their votes and signers. |
| 0x4C | Signatures | bulk | Certificates with their signatures. |
| 0x4D | Lines request | control | Asks for one page of the lines a certificate proof covers. |
| 0x4E | Lines | bulk | The 1,024 lines of the page. |

Types 0x0C to 0x0F are reserved for transaction relay.

A node SHOULD close its connection to a peer that sends a base-family message of a known type that
does not decode exactly as specified below (a count over its cap, a length past the end, trailing
bytes where none are allowed), and MUST NOT act on any part of it. A node MUST NOT act on any part
of a BFT-family message that does not decode exactly or fails a check below, and MAY close the
connection.

## Hello

After the handshake, each side sends a hello once.

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Type | 1 | byte | 0x07. |
| Version | 2 | unsigned integer | The protocol version: 1 for the protocol described here. |
| Capabilities | 8 | bit set | Bit 0: speaks Crosslink's extensions (types 0x40 to 0x7F). Bit 1: reserved. Bit 2: answers tip and proof requests. Bit 3: reads the requests of [Proofs of certificates](#proofs-of-certificates). |

A receiver MUST allow trailing bytes after the capabilities, so that a later version may append
fields, and does not close the connection because the version differs: it uses the version only to
tell a message of a later protocol from a malformed one. A node SHOULD NOT send a request of a type
0x40 to 0x7F to a peer whose hello does not set bit 0, a tip or proof request to one whose hello
does not set bit 2, or a request of type 0x47, 0x49, 0x4B or 0x4D to one whose hello does not set
bit 3. A node that has not yet received a peer's hello treats the peer as having no capabilities.

## Peer addresses and discovery

A peer is addressed by its STP address, 56 bytes:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| IP address | 16 | byte string | An IPv6 address; an IPv4 address in its mapped form. |
| Port and suite | 8 | unsigned integer | Bits 0 to 15: the port. Bits 16 to 63: the identifier of the cryptographic suite the peer's STP uses. |
| Key | 32 | byte string | The peer's STP public key. |

A node starts with the addresses of some initial peers from its configuration, and dials them
whenever it holds no connection to them. A peer address list message is the type byte followed by
any number of STP addresses, back to back; the receiver ignores a trailing partial address and its
own addresses. A node SHOULD send such lists to its peers from time to time, and MUST treat an
address it receives as a hint only: it may be false, and a node MUST NOT take a connection to an
address for a connection to the key it names unless the handshake shows that key.

A node behind a firewall that does not accept connections can ask a peer to arrange a hole punch. It
sends a want-hole-punch message to a peer that is connected to the target. The message is the type
byte and the target's connection key:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| IP address | 16 | byte string | The target's IPv6 address. |
| Port | 2 | unsigned integer | The target's port. |
| Key digest | 2 | unsigned integer | Fifteen bits of a digest of the target's STP key, which tell two peers behind one address apart. |

A peer that is connected to the target sends it a try-hole-punch message, which is the type byte and
the STP address of the node that asked. A node that receives a try-hole-punch for an address to
which it is not connected SHOULD connect to that address; both sides then send to each other.

Finalizers are found as any peer is: a finalizer learns the addresses of the members of the voting
roster from its initial peers, from peer address lists and from the connections it accepts. A peer
is known to be a given finalizer only when it has shown, on the connection, that it holds that
finalizer's voting key ([Peer identity and handshake](#peer-identity-and-handshake)). A finalizer
SHOULD hold connections to as many members of the voting roster as it can, as the finalizer
discovery and connections of Crosslink: BFT Protocol specify
[^crosslink-bft-protocol-finalizer-discovery-and-connections].

## NewNet

NewNet's messages share STP's connections and carry:

- Blocks and transactions: a node tells its peers the blocks near its tip and the transactions in
  its mempool, and a peer asks for the ones it lacks.
- Sync of decided TFCs: a node reports how many BFT heights it has decided, and a node catching up
  requests ranges of decided heights, each with its certificate.
- Proofs of chain work: a node asks a peer to prove the total work of a chain it claims.
- Proofs of certificates: a node asks a peer for one proof that stands for the signatures of a whole
  list of fat pointers, and fetches TFCs and blocks without the signatures it covers.
- BFT messages: the proposals and votes that finalizers send each other, and the proofs that tie a
  finalizer's key to a connection.

The following sections give each message and what a node owes in answer.

## Block relay

Block relay is by pull: a node tells a peer which blocks it has, and the peer asks for the ones it
lacks. A node sends a block only when asked.

### Chain status

A chain status message tells a peer the blocks near the sender's tip, including blocks on branches
other than its best chain. A node sends one to a peer when its tip changes and from time to time
otherwise. It has the type byte 0x01 and then

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Queue length $q ⦂ \mathbb{N}$ | 1 | unsigned integer | The number of hashes that follow. |
| Queued hashes | $32q$ | byte strings | Hashes of blocks the sender holds but has not yet committed to its chain. |
| Tip height | 4 | unsigned integer | The height of the tip of the sender's best chain. |
| Finalized height | 4 | unsigned integer | The height of the deepest block of the sender's chain that it no longer reorganizes. |
| Hashes offset | 2 | unsigned integer | The offset of the hash list from the start of the tip height field. |
| Branches | variable | branch records | One record for each branch, described below. |
| Hashes | variable | byte strings | The block hashes, 32 bytes each, in branch order. |

A branch record is

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Parent index | 2 | unsigned integer | The index in the hash list of the hash of the block before the branch's first block. |
| End index | 2 | unsigned integer | The index one past the branch's last hash. |
| First height | 4 | unsigned integer | Present only if the parent index equals the cursor, below. The height of the branch's first block. |

The branches are read in order with a cursor into the hash list, which starts at 0. A branch whose
parent index equals the cursor starts a tree of its own: the hash at the cursor is its parent, which
is not itself a block of the branch, the cursor advances past it, and the record carries the height
of the branch's first block. Any other branch has a parent index below the cursor; its parent is a
hash already listed, and the first block's height is one more than the parent's. The branch's blocks
are the hashes from the cursor to its end index, each the child of the one before, and the cursor
moves to the end index. A parent index above the cursor, an end index not above the cursor, or an
end index past the list is malformed. The branch records end where the hash list begins.

A status holds the sender's best chain first, and the blocks of each branch near the tip of that
chain. A node that is far behind a peer learns the hashes it needs only from the peer's statuses, so
a node answers a peer whose tip is far below its own with a status that holds a window of its best
chain just after the last block the two share, instead of its near-tip chains, and sends the next
window as the peer advances.

A receiver treats the hashes of a status as claims. It MUST NOT treat a block as valid because a
peer lists it.

### Block request and block chunk

A block request has the type byte 0x03 and

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Height | 4 | unsigned integer | The height of the block, or $2^{32} - 1$ if the requester does not know it. |
| Hash | 32 | byte string | The hash of the block, or 32 zero bytes to ask by height alone. |
| Offset | 4 | unsigned integer | The byte offset at which the answer starts; 0 to ask for all of it. |
| Signatures | 1 | byte | 1 to ask for the signatures of the block's fat pointer with the block, 0 to ask for the block alone. |

The *block data* is the serialized block and then, if the signatures byte is 1, the signatures of its
fat pointer in increasing position, each with its scheme tag.

A node that receives a request for a block it holds answers with a block chunk, on the bulk channel.
If the hash is zero, it answers with the block at that height on its best chain, if it has one. If
the height is $2^{32} - 1$, it puts the block's real height in the chunk. A node that does not hold
the block, or lacks the signatures it is asked for, sends nothing.

A block chunk has the type byte 0x02 and

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Offset | 4 | unsigned integer | The offset of this chunk's data in the block data. |
| Size | 4 | unsigned integer | The size of the whole block data. |
| Height | 4 | unsigned integer | The block's height. |
| Hash | 32 | byte string | The block's hash. |
| Signatures | 1 | byte | The signatures byte of the request. |
| Data | variable | bytes | The block data from the offset, or a part of that. |

The block data fits in a single message, so the sender sends the rest of it from the requested
offset in one chunk. A receiver MUST be able to take block data in several chunks, and may resume
from the highest contiguous prefix it holds by asking again with that offset. A receiver ignores a
chunk of a block it did not ask for, or whose signatures byte is not that of its request.

A node MUST validate a block fully before it relays it. A node that receives a block that fails
validation SHOULD drop the peer that sent it, and SHOULD ask a different peer for that hash.

## Transaction relay

Transaction relay is by pull. The transactions are those of Zcash, in the serialization of their
version, and a message names one by its transaction identifier, together with its authorizing data
commitment when the version has one (ZIP 244 [^zip-0244]).

A transaction identifier in these messages is

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Kind | 1 | unsigned integer | 0 for an identifier that is a transaction hash only (versions before 5); 1 for one that also carries the authorizing data commitment. |
| Transaction ID | 32 | byte string | The transaction's identifier. |
| Authorizing data commitment | 32 | byte string | Present only if the kind is 1. |

A transaction status message (type byte 0x08) lists part of the sender's mempool:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Total | 4 | unsigned integer | The number of transactions in the sender's mempool. |
| Count | 2 | unsigned integer | The number of entries that follow, at most $\mathsf{MAX\_TX\_STATUS\_ENTRIES}$. |
| Entries | variable | identifier and size | Each a transaction identifier and a 4-byte size of the serialized transaction. |

A transaction request (type byte 0x09) is a 2-byte count, at most $\mathsf{MAX\_TXS\_PER\_MESSAGE}$,
and that many transaction identifiers. A node that receives one answers with the transactions it
still holds, in transactions messages. A transactions message (type byte 0x0A) is a 2-byte count, at
most $\mathsf{MAX\_TXS\_PER\_MESSAGE}$, and for each transaction its 4-byte length and its
serialization, the message being at most $\mathsf{MAX\_TX\_MESSAGE\_SIZE}$ bytes. A mempool request
(type byte 0x0B) has no body; the node that receives it answers with transaction status messages
that list its mempool.

A receiver MUST refuse a listed size, or a length, over the size of the largest transaction a block
can hold, and a transactions message whose transactions are not exactly filled by their lengths. A
node MUST validate a transaction as it does one received by any other means before it relays it.

## Chain of TFCs

A node catching up on the chain of TFCs uses three messages.

A decided-length message (type byte 0x40) has one field, the number of BFT heights the sender has
decided, an 8-byte integer. A node SHOULD send it to its peers when it decides a height, and from
time to time. A receiver uses it only to learn how far a peer has got.

A BFT request (type byte 0x41) has

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| First height | 8 | unsigned integer | The first BFT height wanted. |
| Count | 2 | unsigned integer | The number of heights wanted; a count over $\mathsf{MAX\_DECISIONS\_PER\_MESSAGE}$ is read as that maximum. |

A node that receives a request and holds the decision of the first height with its signatures answers
with a BFT decisions message holding consecutive decided heights from the first requested, as many as
it holds with their signatures up to the count and the message's size limit, and at least the first,
however large. A node that does not hold the first so sends nothing.

A BFT decisions message (type byte 0x42) is a 2-byte count of decisions, at most
$\mathsf{MAX\_DECISIONS\_PER\_MESSAGE}$, and the decisions, whose heights are consecutive: each is
one more than the one before, and none follows $2^{64} - 1$. Each decision is

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| BFT height | 8 | unsigned integer | The height decided. |
| TFC length | 4 | unsigned integer | The length of the next field. |
| TFC | variable | bytes | The TFC in its canonical encoding (see the encoding of a trailing finality certificate [^crosslink-finality-encoding-of-a-trailing-finality-certificate]). In the first decision, its parent signatures follow it. |
| Fat pointer length | 4 | unsigned integer | The length of the fat pointer. |
| Fat pointer | variable | bytes | The fat pointer to the TFC (see the fat pointer [^crosslink-finality-fat-pointer]). |

The certificate of a decision is its fat pointer.

A decision MUST have a TFC with at least one header, since the snapshot of a TFC is the parent of
its first header. A receiver MUST refuse a message with bytes after its last decision, a length that
runs past the end of the message, a TFC that is not in canonical encoding, parent signatures whose
digest is not the TFC's, and a TFC longer than $\mathsf{MAX\_PROPOSAL\_SIZE}$ with its parent
signatures. It MUST also refuse a decision after the first whose TFC has a parent fat pointer other
than the fat pointer of the decision before.

TODO: The encoding of the fat pointer under the post-quantum voting keys, whose signatures differ in size.

A node that receives a decided height checks it as it checks any TFC given with a fat pointer: its
snapshot and headers by the rules of Crosslink: Trailing Finality [^crosslink-finality], and the fat
pointer against the voting roster of that height, by its signatures or by a certificate proof
([Proofs of certificates](#proofs-of-certificates)). The signers of the fat pointer MUST hold more
than two thirds of the roster's stake. A decided height is data: a node that receives one
does not vote on it. If the node has already decided that height, a decision that names a different
TFC is handled as conflicting trailing finality certificates are
[^crosslink-finality-conflicting-trailing-finality-certificates].

A node that receives a decision for its next BFT height that it did not ask for MAY store it at
once. It SHOULD keep no other decision it did not ask for.

## Proofs of chain work

A node that is far behind a peer's tip needs to decide which peers claim the heaviest chain without
downloading it. It uses the chain history trees of ZIP 221 [^zip-0221]. Every block header commits
to the root of the history tree of the blocks before it, and every node of the tree carries the
total work beneath it. A node asks a peer for a tip, which names a header and the roots of the trees
that lead to it, and then for samples. A sample shows a block at an offset into the total work: its
header, its leaf and the nodes that join the leaf to the root. A chain padded with invented work
fails the sampling in proportion to the padding [^FlyClient].

A node asks a peer for a proof only when the peer's tip is far enough above its own that the peer's
blocks could matter to it, and only from a peer that announced the capability.

### Tip

A tip request (type byte 0x43) has no body. A node that has a proof to offer answers with a tip
message (type byte 0x44) for the tip of its best chain:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Height | 4 | unsigned integer | The height of the tip. 0 means that the sender has no proof to offer, and nothing follows. |
| Header | variable | length, header and opening | A 4-byte length, then the block header of the tip in its consensus serialization, then its opening. |
| Authorizing data root | 32 | byte string | The block's authorizing data root, which the header commits to together with the history tree root. |
| Root count | 1 | unsigned integer | The number of history trees that lead to the tip: one for each network upgrade at or after the first that has a history tree, as of ZIP 221. |
| Roots | variable | length and node | For each tree, a 2-byte length and the root node in the serialization of ZIP 221 for that upgrade. |

The opening is what the header's block commitments take of the block beyond the header. Where the
block commits to a certificate history, it is that history's 32-byte root. Otherwise, for a header
of version 5 or above, it is 92 bytes: the fat pointer's fixed part, its bitmap, and the 32-byte
digest of the rest of the fat pointer that the block commitments take
[^crosslink-finality-block-commitments]. For an earlier header it is empty.

A receiver checks the claim before it asks for any sample: that there is one root for each upgrade,
that each root covers exactly the heights of its upgrade's tree, that the header carries valid proof
of work, and that the header commits to the last root.

### Proof

A node that has checked a tip chooses offsets into the total work the roots show, and sends a proof
request (type byte 0x45):

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Tip hash | 32 | byte string | The hash of the header of the tip. |
| Count | 2 | unsigned integer | The number of offsets. |
| Offsets | 16 each | unsigned integers | Offsets into the total work. |

The receiver MUST refuse a request with more than $\mathsf{PROOF\_SAMPLES}$ offsets plus one for
each tree after the first.

The verifier draws the offsets at random, so that they crowd toward the tip: for a uniform random
variable $u ⦂ \mathbb{R}$ in $[0, 1)$ the offset is $x \cdot \Lambda$ where $\Lambda ⦂ \mathbb{N}$
is the total work and $x ⦂ \mathbb{R} = 1 - \theta^{u}$, with $\theta ⦂ \mathbb{R}$ the share of the
total work that the last $t ⦂ \mathbb{N}$ blocks have, at the tip's difficulty, bounded below by
$10^{-9}$ and above by $\tfrac{1}{2}$. Here $t$ is a tenth of the number of blocks from the
verifier's own tip to the peer's, but at least 2 and at most $\mathsf{SLACK\_BLOCKS}$. The verifier
sets one offset to the work of its own chain, which shows whether the peer's chain extends it. In
addition the verifier asks for the first block of each tree after the first, whose header commits to
the tree before it and so ties the trees to one another.

The prover answers with a proof message (type byte 0x46), on the bulk channel:

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Tip hash | 32 | byte string | The tip the proof is for. |
| Count | 2 | unsigned integer | The number of samples; 0 if the prover cannot prove that tip. |
| Samples | variable | samples | Each as below. |

A sample is the block's height (4 bytes), its header (a 4-byte length, the serialization and the
opening, as in a tip), its
authorizing data root (32 bytes), its leaf (a 2-byte length and the node), and a path (a 1-byte
count and that many nodes, each a 2-byte length and the node).

A verifier accepts a proof if, for every offset asked, the sample

- is in the tree that holds the offset, and its leaf describes its header: the hash, height, time,
  target and work of the header;
- has a header with valid proof of work;
- has a path which, with the leaf, gives the root the tip named for the tree;
- has a leaf whose position, counted in work, includes the offset; and
- has a header that commits to the blocks before it: the root of its tree before its leaf, or, for
  the first block of a tree, the root of the tree before it.

The claim then stands for the whole of the work in the roots. With $\mathsf{PROOF\_SAMPLES}$
samples, a prover that invented a share of the work is caught with a probability that grows with the
share (see [Rationale for proofs of chain work](#rationale-for-proofs-of-chain-work)); the verifier
MAY ask for fewer samples than the most a prover answers.

The difficulty adjustment of the sampled blocks is not checked. The proof only chooses where block
downloads start and tells a node whether it is too far behind its peers to mine. A proven lead keeps
a node from mining only while blocks of the proven chain keep arriving. A proof never makes a block
valid: every block is validated fully when it arrives, and a peer whose proof does not verify, or
whose blocks do not, is dropped.

The slack is the work of the last $\mathsf{SLACK\_BLOCKS}$ blocks at the proven tip's difficulty. A
node SHOULD NOT start block downloads from a peer whose proven work is less than that of another
peer by more than the slack, except from peers whose tips are near its own, and MUST NOT download
from a peer that proves a chain conflicting with the node's own finalized chain. The node's fork
choice (the fork choice of Crosslink: Trailing Finality [^crosslink-finality-fork-choice]) does not
follow such a chain, even a heavier one.

## Proofs of certificates

A node that joins the network checks a precommit quorum for every TFC and for the fat pointers of
its blocks. The signatures are most of what it would download for that. A certificate proof stands
for them: one proof shows that every fat pointer of a list, from the first one on, has a precommit
quorum. A node that holds the proof downloads every TFC and every block, and none of the signatures
the proof covers.

A proof is extended by one fat pointer at a time. Whoever extends it proves the precommit quorum of
the next fat pointer from its signatures, and proves that the proof before it was valid. Making
proofs is optional: a node that makes none can still use and serve the proofs of others.

### Lists of fat pointers

There are two lists, each with proofs of its own, numbered by a *chain byte*:

- Chain 0, the *TFC list*. Entry $i ⦂ \mathbb{N}$, from 0, is the fat pointer to the TFC of BFT
  height $i + 1$, exactly as the TFC of height $i + 2$ carries it. An entry therefore exists once the
  TFC after the one it names is decided.
- Chain 1, the *PoW list*. Its entries are, in order of height, the fat pointers of the final blocks
  that name a TFC their parent does not name. Final blocks are those of the node's best chain that
  it no longer reorganizes.

The genesis TFC has no signers, and a fat pointer to it is in neither list. The two lists can hold
different fat pointers for one TFC, because a block may name other signers than the next TFC does.

A *line* is a 32-byte hash that stands for one entry. $\mathsf{K}(x)$ is Keccak-256 [^Keccak] with
Keccak's original padding, and $\|$ is concatenation. For an entry whose TFC has a voting roster
[^crosslink-staking-voting-roster] of $n ⦂ \mathbb{N}$ seats, let $w ⦂ \mathbb{N}$ be the least power
of two that is at least $n$. The line is
$$\mathsf{K}(\mathsf{vote} \,\|\, \mathsf{roster} \,\|\, \mathsf{signers} \,\|\, \mathsf{count}(w) \,\|\, \mathsf{count}(w + n))$$
where

- $\mathsf{vote}$ is the vote digest of the precommit the fat pointer carries, under the vote
  namespace of its BFT height (votes [^crosslink-bft-protocol-votes]);
- $\mathsf{roster}$ is the root of a binary Merkle tree of $w$ leaves in roster order. The leaf of a
  seat is the 32-byte output of BLAKE3 in key derivation mode, with the context string
  `crosslink_zkp_epoch 2026-12-18 roster leaf v1`, over the seat's hot key without its scheme tag,
  its stake in 8 bytes, and its finalizer identity. A leaf past the last seat is 32 zero bytes. A
  node of the tree is the output of the same mode over its left child followed by its right child,
  with the context string `crosslink_zkp_epoch 2026-12-18 roster node v1`;
- $\mathsf{signers}$ is the root of a binary Merkle tree of $w$ leaves in roster order, whose leaf is
  $\mathsf{K}$ of the 16-byte integer 1 for a seat that signed and of the 16-byte integer 0 for any
  other, and whose node is $\mathsf{K}$ of its left child followed by its right child; and
- $\mathsf{count}(e)$ is 16 bytes: the polynomial $x^e$ over $\mathrm{GF}(2)$ modulo
  $x^{64} + x^4 + x^3 + x + 1$, as an 8-byte integer whose bit $i$ is the coefficient of $x^i$, then
  8 zero bytes.

A line exists only for a fat pointer that names a precommit quorum of a roster whose hot keys are all
BLINCS keys. A list ends before its first entry that has no line.

The lines of a list are committed to as the roots of full binary trees over them, the largest tree
first, whose node is $\mathsf{K}$ of its left child followed by its right child. A list of $n$ lines
has one tree of $2^h$ lines for each bit $h$ set in $n$. Its *commitment* is $\mathsf{K}$ of $n$ in 16
bytes, followed by 32 values of 32 bytes: for each $h$ from 0 to 31, the root of the tree of $2^h$
lines, or zero bytes if there is none. A certificate proof is checked against the commitment alone.

A *page* is 1,024 consecutive lines whose first index is a multiple of 1,024. Page $k ⦂ \mathbb{N}$
starts at line $1024k$. Its root is the root of the full binary tree over its lines.

TODO: The proof system, the bytes of a proof, and how a proof is checked against a commitment, in enough detail for a second implementation. Code: `pq-fat-pointer/recursion-vm`.

### Certificate proof request and certificate proof

A certificate proof request (type byte 0x47) has

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Chain | 1 | byte | The chain byte of the list. |
| Lines held | 4 | unsigned integer | The length of the longest proof of the list the requester holds; 0 if it holds none. |

A node that holds a proof of more lines answers with the longest it has, in a certificate proof
message. Any other node sends nothing. A node MUST NOT serve a proof unless every line of it is the
line of the same entry in the node's own list.

A certificate proof message (type byte 0x48) has

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Chain | 1 | byte | The chain byte of the list. |
| Length $n ⦂ \mathbb{N}$ | 4 | unsigned integer | The number of lines the proof covers, at least 1. |
| Last height | 4 | unsigned integer | For chain 0, the BFT height of the last entry, which is $n$. For chain 1, the height of the block that carries the last entry. |
| Page roots | $32 \lfloor n / 1024 \rfloor$ | byte strings | The root of each full page, in order. |
| Last lines | $32 (n \bmod 1024)$ | byte strings | The lines after the last full page, in order. |
| Proof | variable | bytes | The proof, to the end of the message; at least 1 byte and at most $\mathsf{MAX\_CERTIFICATE\_PROOF\_SIZE}$. |

A receiver ignores a certificate proof it did not ask for, and one of no more lines than it said it
holds. It computes the commitment from the length, the page roots and the last lines, and checks the
proof against it. If the proof does not verify, the receiver MUST NOT use any part of the message,
and SHOULD NOT ask that peer for proofs again on the connection. If it verifies, the last lines, and
the lines of a page that hash to its page root, are *proven lines*. The proof does not cover the last
height of chain 1, which only tells the receiver what to ask for without signatures.

### Lines request and lines

A lines request (type byte 0x4D) has

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Chain | 1 | byte | The chain byte of the list. |
| Page | 4 | unsigned integer | The number of the page wanted. |

A node whose own list has the whole page answers with a lines message. Any other node sends nothing.

A lines message (type byte 0x4E) has

| Field | Size (bytes) | Type | Meaning |
|---|---|---|---|
| Chain | 1 | byte | The chain byte of the request. |
| Page | 4 | unsigned integer | The page of the request. |
| Lines | 32,768 | byte strings | The 1,024 lines of the page, in order. |

A receiver MUST NOT use the lines unless their root is the page root that a proof it has checked
gives for that page. It can ask any peer for a page, since the page root settles what the lines are.

### Decided heights without signatures

A BFT request without signatures (type byte 0x49) has the fields of a BFT request. A node that holds
the decision of the first height answers with a BFT decisions message without signatures (type byte
0x4A), as it answers a BFT request, whether or not it holds the signatures.

The answer has the layout of a BFT decisions message, with two differences: no parent signatures
follow the TFC of the first decision, and each fat pointer is its fixed part and its bitmap alone,
60 bytes. A receiver MUST refuse what it refuses in a BFT decisions message, so far as the fields are
present, and ignores an answer it did not ask for.

A TFC carries the digest of its parent signatures, and a certificate proof does not show that the
digest is right. A node that takes the parent's fat pointer on a proof does not check the digest.
The TFC's hash covers it, so the precommit quorum for the TFC itself vouches for it.

### Signatures request and signatures

A signatures request (type byte 0x4B) is a 1-byte count, from 1 to
$\mathsf{MAX\_SIGNATURES\_ASKED}$, and that many fat pointers without their signatures, 60 bytes
each.

A node that holds the signatures of any of them answers with a signatures message (type byte 0x4C): a
1-byte count, from 1 to $\mathsf{MAX\_SIGNATURES\_ASKED}$, and for each a 4-byte length and the fat
pointer with its signatures (see the fat pointer [^crosslink-finality-fat-pointer]). It MAY leave
some out to bound the size of the message. A node that holds none sends nothing. A receiver uses an
entry only for a fat pointer with the same 60 bytes, and checks its signatures before it relies on
them.

### When a proof stands for signatures

A node MUST compute the line of a fat pointer itself, from the fat pointer's fixed part and bitmap
and from the voting roster and vote namespace that its own chains give the BFT height. If that line
is a proven line of either list, the node MAY take the signatures of the fat pointer to be valid
without reading them. It checks every other rule for the fat pointer, the TFC and the block.

A proven line says that the signers the line names, a quorum of the roster the line names, signed the
precommit the line names. That is true wherever the line stands, so a line of either list serves for
a fat pointer of the other. A roster of invented keys gives other lines than those the node computes.

As its own list reaches an entry, a node compares its own line with the proven line of the same
index. If the two differ, the proof is of another chain: the node MUST NOT extend or serve that
proof, and SHOULD ask another peer for one.

A certificate proof covers signatures alone. In particular:

- A proof of the PoW list covers the fat pointers that final blocks carry. It shows nothing about
  proof of work, transactions or any other rule for a block. A node downloads every block and
  validates it fully, and checks a peer's claim of work as
  [Proofs of chain work](#proofs-of-chain-work) says.
- A proof changes no rule for the validity of a TFC or a block. While a fat pointer has neither a
  proof nor signatures, what depends on it is not yet determinable, and a node MUST NOT refuse a TFC
  or a block because no proof covers it.
- If the proof system had a fault, a false proof could mislead a node that relies on it about which
  fat pointers a quorum signed. A node that checked the signatures itself is unaffected.

### Syncing with proofs

A node that relies on proofs asks its peers for one of each list when it starts to sync, and for a
longer one from time to time while a peer is ahead of it. If a peer does not answer, it asks another.
It fetches the pages of lines as its own lists reach them. It MAY therefore skip

- every signature that a proven line stands for, in decisions and in blocks; and
- every certificate proof but the longest of each list, since that one covers what a shorter one does.

It skips no TFC and no block.

The newest fat pointers are past the end of any proof, since proving takes time, and since no later TFC
carries the fat pointer to the newest decided TFC. The end of the TFC list, for this purpose, is the
last height of the longest proof of it the node holds, and likewise for the PoW list.

- **Up to the end.** A node SHOULD ask for decided heights and for final blocks up to the end of the
  list without signatures ([Block request and block chunk](#block-request-and-block-chunk)).
- **Past the end.** It SHOULD ask for what is past the end with signatures.
- **Before the first proof.** Until it holds a proof of a list, it SHOULD ask with signatures for the
  newest $\mathsf{UNPROVEN\_MARGIN}$ of a peer's decided heights or final blocks, and MAY ask for
  older ones without.
- **Fallback.** If the next decided height or block to take is up to the end and lacks only the
  evidence for a fat pointer for $\mathsf{PROOF\_WAIT}$, the node SHOULD ask for the signatures, and for
  a while ask for everything with signatures. If it is past the end, it SHOULD ask at once.
- **Signatures that do not come.** If no peer sends valid signatures for a fat pointer, the node
  drops the decision or the block that carries it, and fetches it again with its signatures from
  another peer. A peer can send signers of its own invention, which no signatures match.

Signatures are asked for by a signatures request, a BFT request, or a block request whose signatures
byte is 1. A node that has decided every height its peers have takes part in the BFT protocol as any
other node does, and gets the signatures of later precommits from the votes themselves.

A node that took a fat pointer on a proof cannot supply its signatures. A node SHOULD keep the
signatures it holds at least until a proof that it holds covers them: once no node has them, that
part of the list can never be proven.

## Peer identity and handshake

Each node has an STP key, which is its identity as a peer. A node that holds a voting key shows it
to each peer, on each connection, with a finalizer hello (tag 0xB0): one message, with no
acknowledgement, that names the sender's finalizer identity and hot key and is signed by that key
over the connection's handshake hash. Its encoding, which hellos a receiver accepts, and which
connection a receiver uses when several show the same member of its voting roster
[^crosslink-staking-voting-roster] are specified by the finalizer discovery and connections of
Crosslink: BFT Protocol [^crosslink-bft-protocol-finalizer-discovery-and-connections].
A connection whose hello the receiver accepted has the BFT identity of that roster member; any other
connection has none.

TODO: The context string of the hello, and the encodings of the key and signature under the post-quantum voting keys.

Rules:

- **H1.** A node that holds a voting key MUST send a finalizer hello on every connection it holds.
  It SHOULD send it again from time to time, about once a second, so that a peer that started
  tracking the connection late, or lost its state, learns the key.
- **H2.** A receiver forgets the identity of a connection when the connection closes, when a new
  handshake replaces it, and when a change of voting roster removes its seat.

The hello says that the sender holds the voting key. A node learns a finalizer's address as it
learns any peer's ([Peer addresses and discovery](#peer-addresses-and-discovery)), and trusts the
key on a connection only after a hello.

## BFT messages

Messages in the BFT family have a first byte whose highest bit is 1; the byte is the tag. The tag is
followed by a version byte, 2. Three tags are used.

| Tag | Name | Channel | Meaning |
|---|---|---|---|
| 0xB0 | Finalizer hello | live | Shows a voting key on the connection ([Peer identity and handshake](#peer-identity-and-handshake)). |
| 0xB1 | BFT status | live | A hint of where the sender is and which votes it holds: 176 bytes. |
| 0xB2 | BFT frame | live if it holds a single vote and nothing else, else bulk | Votes, with a proposal, certificates or both. |

Tags 0xB3 to 0xBF are reserved, and a node ignores them. The byte layout of the status and the
frame, the records inside them (votes, proposal headers, certificate descriptors), what a node
answers to a status, and what a finalizer does with a frame are specified by the wire encoding of
Crosslink: BFT Protocol [^crosslink-bft-protocol-wire-encoding]. A proposal travels
whole, inside a frame, in a single message. Each proposal and vote carries one signature, and a
proposer signs only its proposal header. A node that holds no voting key need not send or receive
BFT-family messages. A finalizer sends BFT-family messages once its best chain reaches $h_1$, the
height whose stake selects the roster of BFT height 1 (the activation stages of Crosslink: Trailing
Finality [^crosslink-finality-activation-stages]); before that, a node sends base-family messages
only.

The size of a BFT-family message is bounded before it is read. A frame is at most
$22 + 133 + (N + 1) \cdot 168 + \mathsf{MAX\_PROPOSAL\_SIZE}$ bytes, with $N ⦂ \mathbb{N}$ the
number of seats of the voting roster of the BFT height it concerns, and carries at most $N + 1$
groups and, over all its groups and its single vote, at most $N + 1$ votes. A receiver MUST refuse a
larger frame without reading it. For $N = 12$ and the test network's proposal size, that is
1,050,915 bytes. A frame that holds only a vote is 140 bytes.

A receiver ignores a frame for a BFT height other than the one it is working on: a node that is
behind learns decided heights from the base family's chain of TFCs ([Chain of
TFCs](#chain-of-tfcs)), and a node that is ahead does not need the frame. A finalizer sends each
vote it signs to every connection that has a BFT identity, in a frame that holds that vote; since
the transport can lose a message, a finalizer sends its current votes again, as the liveness over a
lossy network of Crosslink: BFT Protocol
[^crosslink-bft-protocol-liveness-over-a-lossy-network] says.

TODO: The tags, versions and encodings of the BFT-family messages under the post-quantum voting keys.

## Coexistence with the Zcash peer-to-peer protocol

NewNet carries what only Crosslink nodes understand. The Zcash peer-to-peer protocol is the protocol
of nodes that do not run NewNet. A Crosslink node's blocks and transactions are Zcash's, so what a
node receives over NewNet is validated by the Zcash rules of block and transaction validity
unchanged, and a node that also speaks the Zcash peer-to-peer protocol follows that protocol's
specification for it.

TODO: Cite the specification of the Zcash peer-to-peer protocol.

TODO: Does NewNet replace the Zcash peer-to-peer protocol on Mainnet, or do the two run side by side?

## Values per network

| Constant | Crosslink test network | Mainnet |
|---|---|---|
| $\mathsf{MAX\_MESSAGE\_SIZE} ⦂ \mathbb{N}$ | 4,194,304 bytes | TODO |
| $\mathsf{MAX\_DECISIONS\_PER\_MESSAGE} ⦂ \mathbb{N}$ | 64 | TODO |
| $\mathsf{MAX\_TX\_STATUS\_ENTRIES} ⦂ \mathbb{N}$ | 256 | TODO |
| $\mathsf{MAX\_TXS\_PER\_MESSAGE} ⦂ \mathbb{N}$ | 64 | TODO |
| $\mathsf{MAX\_TX\_MESSAGE\_SIZE} ⦂ \mathbb{N}$ | 1,048,576 bytes | TODO |
| $\mathsf{MAX\_PROPOSAL\_SIZE} ⦂ \mathbb{N}$ | 1,048,576 bytes | TODO |
| $\mathsf{PROOF\_SAMPLES} ⦂ \mathbb{N}$ | 60 | TODO |
| $\mathsf{MAX\_CERTIFICATE\_PROOF\_SIZE} ⦂ \mathbb{N}$ | 1,048,576 bytes | TODO |
| $\mathsf{MAX\_SIGNATURES\_ASKED} ⦂ \mathbb{N}$ | 16 | TODO |
| $\mathsf{PROOF\_WAIT} ⦂ \mathbb{N}$ | 20 seconds | TODO |
| $\mathsf{UNPROVEN\_MARGIN} ⦂ \mathbb{N}$ | 16 | TODO |

$\mathsf{SLACK\_BLOCKS} ⦂ \mathbb{N}$ is the reorganization limit that Zcash nodes enforce.
$\mathsf{MAX\_PROPOSAL\_SIZE}$ is the constant of the same name in Crosslink: BFT Protocol
[^crosslink-bft-protocol].


# Rationale

## Rationale for a new transport

The messages that finalizers exchange are short and frequent, and a vote that arrives late is of no
use, so a connection that resends a lost message in order, as TCP does, stalls everything behind it.
A datagram transport with separate channels lets votes pass while a block is still arriving, and
lets nodes behind network address translation find each other by hole punching. Encryption and
authentication are in the transport, so the key a finalizer proves is bound to the connection.

## Rationale for separate channels

Without them, a block sent to a peer delays the vote behind it, and a resend of votes can crowd out
a request. Sharing bandwidth between busy channels bounds the harm either can do to the other.

## Rationale for one family byte

Both protocols share one transport endpoint, which cannot say which send queue a received message
travelled on, so the first byte of a message says which consumer owns it. Types 0x40 to 0x7F are
Crosslink's extensions to a base protocol that does not depend on BFT, so that a node that runs only
the base protocol ignores what it does not need.

## Rationale for pull-based relay

A peer that only lists identifiers and sends bodies on request never sends a transaction to a node
that already has it, and a node never accepts more than it asked for. The same holds for blocks,
with the status tree in place of a list of identifiers: it lets a node see the competing branches at
a peer's tip, which a Crosslink node needs because its fork choice depends on which branches exist.

## Rationale for proofs of chain work

A node that believes the peer with the highest claimed tip downloads forever from one that lies.
Sampling bounds the lie cheaply, and full validation makes it harmless to correctness. The proof
does not check difficulty adjustment: a miner with a third of the honest hash power that put all its
work into one block of very high declared difficulty would show more work than the honest chain
about 28% of the time [^FlyClient]. A sound check needs the blocks before each sample proven against
the same root, which roughly triples a proof, and buys little since a forged proof only delays a
node's downloads from honest peers until the honest chain outgrows the claim, and its mining for as
long as one block may take to download.

## Rationale for decided TFCs travelling as data

A decided height carries its fat pointer, so a node need not join the BFT protocol to follow the
chain of TFCs. It verifies every height itself against the voting roster, so no peer is trusted.
Fetching ranges lets a node catch up as fast as the blocks that cite the TFCs, not one height per
round trip of the BFT protocol.

## Rationale for proofs of certificates

A hot signature is thousands of bytes, because it rests on hash functions alone, and a fat pointer
carries one from each signer. A proof that covers a list from its start stays at a few hundred
kilobytes, and checking it takes a fraction of a second, whatever the length of the list.

The node computes every line from its own chains, so a proof need not show that the rosters are
right, that heights follow each other or that no entry repeats.

The lists are separate because a miner chooses which signers a block names. A line names no list,
since what it says is true in both. Where the two lists hold the same fat pointer, one proof of its
precommit quorum serves to extend both.

Lines are sent by the page so that the message with the proof stays small for a long list, and a node
fetches only the lines it is about to use. The fallback to signatures bounds the wait for peers that
make no proofs, or that make them more slowly than TFCs are decided.

## Rationale for signing the handshake hash

A signature over a fresh handshake hash cannot be replayed on another connection, and ties the
voting key to the STP key of the connection.

## Rationale for whole proposals and one proposer signature

A proposal is at most about a megabyte, a few hundred times the size of a vote. Sending it whole
inside a frame, on the bulk channel, lets the receiver check its hash once. A decision needs no
proposer signature, since the fat pointer already proves it; the proposer signs only the header, so
that a receiver can tell who proposed before it reads the body.

## Rationale for a status being only a hint

A node that is told where a peer is can send it the one frame it lacks, instead of everything it
holds. A false status costs the sender bandwidth and the receiver nothing, since every vote and
certificate in a frame is checked on its own.


# Deployment

This ZIP is deployed with the network upgrade that activates Crosslink, which Crosslink: Trailing
Finality specifies [^crosslink-finality]. It requires Crosslink: Trailing Finality
[^crosslink-finality], Crosslink: Staking [^crosslink-staking] and Crosslink: BFT Protocol
[^crosslink-bft-protocol].

TODO: Name the network upgrade and its ZIP.

A finalizer sends BFT-family messages once its best chain reaches $h_1$; before that, a node sends
base-family messages only.

TODO: Are NewNet and STP in use before Crosslink's network upgrade, and for how long do nodes also speak the Zcash peer-to-peer protocol?


# Reference implementation

TODO: Link the reference implementation.


# Open issues

TODO: The post-quantum voting keys in the BFT-family messages.

TODO: The relation to the Zcash peer-to-peer protocol on Mainnet.

TODO: How does a node on Mainnet find its first peers: by configured addresses alone, or also by DNS seeds?


# References

[^BCP14]: [Information on BCP 14 — "RFC 2119: Key words for use in RFCs to Indicate Requirement Levels" and "RFC 8174: Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words"](https://www.rfc-editor.org/info/bcp14)

[^protocol]: [Zcash Protocol Specification, Version 2026.9.1 [NU7] or later](https://zips.z.cash/protocol/protocol.pdf)

[^protocol-networks]: [Zcash Protocol Specification, Version 2026.9.1 [NU7]. Section 3.12: Mainnet and Testnet](https://zips.z.cash/protocol/protocol.pdf#networks)

[^zip-0200]: [ZIP 200: Network Upgrade Mechanism](https://zips.z.cash/zip-0200)

[^zip-0221]: [ZIP 221: FlyClient - Consensus-Layer Changes](https://zips.z.cash/zip-0221)

[^zip-0244]: [ZIP 244: Transaction Identifier Non-Malleability](https://zips.z.cash/zip-0244)

[^Noise]: [T. Perrin. "The Noise Protocol Framework"](https://noiseprotocol.org/noise.html)

[^FlyClient]: [B. Bünz, L. Kiffer, L. Luu, M. Zamani. "FlyClient: Super-Light Clients for Cryptocurrencies"](https://eprint.iacr.org/2019/226)

[^Keccak]: [G. Bertoni, J. Daemen, M. Peeters, G. Van Assche. "The Keccak reference", Version 3.0](https://keccak.team/files/Keccak-reference-3.0.pdf)

[^crosslink-finality]: [Draft ZIP: Crosslink: Trailing Finality](draft-shieldedlabs-crosslink-finality.md)

[^crosslink-finality-encoding-of-a-trailing-finality-certificate]: [Draft ZIP: Crosslink: Trailing Finality, section "Encoding of a trailing finality certificate"](draft-shieldedlabs-crosslink-finality.md#encoding-of-a-trailing-finality-certificate)

[^crosslink-finality-fat-pointer]: [Draft ZIP: Crosslink: Trailing Finality, section "Fat pointer"](draft-shieldedlabs-crosslink-finality.md#fat-pointer)

[^crosslink-finality-block-commitments]: [Draft ZIP: Crosslink: Trailing Finality, section "Block commitments"](draft-shieldedlabs-crosslink-finality.md#block-commitments)

[^crosslink-finality-conflicting-trailing-finality-certificates]: [Draft ZIP: Crosslink: Trailing Finality, section "Conflicting trailing finality certificates"](draft-shieldedlabs-crosslink-finality.md#conflicting-trailing-finality-certificates)

[^crosslink-finality-fork-choice]: [Draft ZIP: Crosslink: Trailing Finality, section "Fork choice"](draft-shieldedlabs-crosslink-finality.md#fork-choice)

[^crosslink-finality-activation-stages]: [Draft ZIP: Crosslink: Trailing Finality, section "Activation stages"](draft-shieldedlabs-crosslink-finality.md#activation-stages)

[^crosslink-staking]: [Draft ZIP: Crosslink: Staking](draft-shieldedlabs-crosslink-staking.md)

[^crosslink-staking-voting-roster]: [Draft ZIP: Crosslink: Staking, section "Voting roster"](draft-shieldedlabs-crosslink-staking.md#voting-roster)

[^crosslink-bft-protocol]: [Draft ZIP: Crosslink: BFT Protocol](draft-shieldedlabs-crosslink-bft-protocol.md)

[^crosslink-bft-protocol-finalizer-discovery-and-connections]: [Draft ZIP: Crosslink: BFT Protocol, section "Finalizer discovery and connections"](draft-shieldedlabs-crosslink-bft-protocol.md#finalizer-discovery-and-connections)

[^crosslink-bft-protocol-votes]: [Draft ZIP: Crosslink: BFT Protocol, section "Votes"](draft-shieldedlabs-crosslink-bft-protocol.md#votes)

[^crosslink-bft-protocol-wire-encoding]: [Draft ZIP: Crosslink: BFT Protocol, section "Wire encoding"](draft-shieldedlabs-crosslink-bft-protocol.md#wire-encoding)

[^crosslink-bft-protocol-liveness-over-a-lossy-network]: [Draft ZIP: Crosslink: BFT Protocol, section "Liveness over a lossy network"](draft-shieldedlabs-crosslink-bft-protocol.md#liveness-over-a-lossy-network)
