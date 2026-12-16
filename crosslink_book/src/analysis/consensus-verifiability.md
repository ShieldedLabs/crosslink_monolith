# Consensus & Verifiability

Consensus protocols (of the kind used in Zcash) enable anyone to permissionlessly verify that a particular state update has been included in a global consensus. Additionally they enable anyone to construct potential updates and attempt to get them included in consensus.

In this chapter we clarify more precisely the class of consensus protocols we're focused on, as well as what verification, "in consensus", state, and updates mean in this context.

## Human Group Decisions: A Different Kind of Consensus

First, it's important to distinguish the term of art _consensus_ used throughout this book from other uses, especially because many common denotations are *also* frequently and importantly used in the day-to-day reality of working on Zcash, especially social, community, or group consensus about values or directions.

In the rest of this book, when we discuss some group of people arriving at a conclusion or decision by _any_ process, we'll refer to that in terms of "group decision making". So for example rather than saying "when there's widespread consensus on a change to the protocol, ...", we would say "when there's a community decision to change the protocol, ...". 

This leaves the unadorned word "consensus" free in this book to refer specifically to the terchnical term of art in this class of protocol designs.

## Constraining the Protocol Class

From the brief introduction of this chapter, we can infer particular contraints and implications that clarify the class of protocols of interest, one of which is the Crosslink protocol specified in later chapters.

Let's revisit the two introductory sentences:

First:

> Consensus protocols (of the kind used in Zcash) enable anyone to permissionlessly verify that a particular state update has been included in a global consensus.

-and second:

> Additionally they enable anyone to construct potential updates and attempt to get them included in consensus.

### Open Specification

Enabling anyone requires that the protocol must be fully, publicly, and widely specified, so that anyone can interact within the protocol using any technology of their own creation or choosing.

### Permissionless, Peer-to-Peer Networking

"Permissionlessly"[^permissionless-etymology] prevents the protocol from relying on any social authority or identification, since it must enable participants which any authority or identification system is unaware of, or which any authority or identification system has excluded. Thus, the protocol can only rely on the results of pure message passing between otherwise indistinguishable network peers.[^cryptographic-interaction-integrity]

[^permissionless-etymology]: According to ChatGPT, the earliest use of this term comes from [a 2008 p2pfoundation interview of Michel Bauwens by Julien McHardy](https://blog.p2pfoundation.net/design-in-a-p2p-world-interview-by-julien-mchardy/), although it suggests the concept was prevalent in internet engineering and hacker culture as early as the 90's. When I pressed it for earlier examples, it admitted it had no concrete ones but more recent retrospectives writing of the era, primarily [Permissionless, by Kelsie Nabben and Michael Zargham](https://policyreview.info/glossary/permissionlessness). ([ChatGPT transcript](https://chatgpt.com/share/6b12eac6-bc08-83e8-be0f-61c7bc7e1b29))

[^cryptographic-interaction-integrity]: One of the miracles of modern cryptography is to enable arbitrary peers to establish authenticated integrity for their particular history of interactions, although ensuring that two network peers correspond directly to two people or organizations requires out-of-band authentication in this paradigm, to overcome "man-in-the-middle / interceptor attacks". This requirement for out-of-band authentication of a network peer to any entity outside the network does not violate the concept of "permissionlessness", because it's always possible for any two participants to do so, provided they both opt-in, and no third party can prevent that so long as they can authentically communicate.

Importantly in this paradigm *a purported authority preventing participation is indistinguishable from a denial-of-service attacker*. While this may sound contentious in social, legal, political, or ethical terms, in purely *technical terms* it is an extremely compelling simplification which is at the heart of why this class of protocols can have such robust security properties.[^permissionless-introduction]

A challenge to the practical notion of permissionless arises around "the introduction problem": how can a potential new user discover and connect to the network?

There's a social layer of this problem, such as how people learn about the network in the first place, how they decide which software or products to use to interact with the network, and so on. We consider these out-of-scope in this book and design, although they deserve careful consideration for the broader ambitions of projects like Zcash.

There's also a network protocol bootstrapping layer to this problem: how does any software find network peers to interact with?

An extremely idealistic, but worthwhile to consider, introduction protocol might be an unobtrustive way to ask every internet peer a node discovers (such as ubiquitous routers, websites, etc...) if they speak the consensus protocol.

In practice so far, node software typically "hard-codes" a set of introductory peers, presumably selected from a variety of reliable participants to avoid authority/collusion. Different software implementations provide some resilience against exclusion attacks.


XXX FIXME Below
- 




 where a person's locally controlled devices can provide safe, timely guarantees that some globally available state was consistently updated, and to enable people to initiate attempts at such updates.

To do this, a person needs to be able to find determine that a global consensus of the network has recently converged on state which includes the update

 _verify_ that a particular interaction resulted in a change to some _available_, _consistent_, and _global_ state.

### Objectivity and Subjectivity in Consensus

#### Objective Verifiability

Verifying nodes run software which _verifies_ whether a particular ledge history is valid according to consensus rules, which all nodes must agree on to arrive at the same view of the network's ledger. In order to ensure any two nodes would arrive at the same decision as to whether a given history is valid or not, their decision must be _objectively verifiable_. Precisely:

> An **objectively verifiable** property of a ledger history can be computed using _only_ that ledger history as input.

Objectively verifiable properties include all of the _ledger state_ that users care about: balances, when transfers occurred, what authorization criteria were fulfilled to enable a transfer, the current total supply, the supply totals for different shielded pools, how changes to balances and ownership were bundled into (objectively verifiable) transactions, and so forth.

By relying _only_ on the ledger history, and not any other auxillary, node-specific information, a node ensures that a property it verifies is the same value any other node would verify from that same history. If nodes relied on non-objective input to their verification process, they would lose the guarantee that other nodes would arrive at the same conclusion for a given history.

The top-line objectively verifiable property of a ledger history is a boolean value: _consensus-valid_. By accurately _excluding_ any ledger history which is not objectively verifiable as consensus-valid, nodes protect their users from large categories of malice and accident with respect to the ledger state.

#### Intersubjectivity

Nodes, like people, are immersed in subjectivity. Local data and code can compute values locally, which nodes can then rely on innately through the magic of computation, but there's no a priori guarantee any other entity has access to the the same input or calculated data. Furthermore, if presented with arbitrary data along with a claim that it is a conclusion or result of some kind of verification, a node can only rely on this claim by either performing their own verification locally, or relying on the third party as an authority (or anyone who can foil authentication attempts of that authority).

When performing local verification, a wonderful advancement Zcash in particular has leveraged are proofs-of-integrity which allow verifying a claim objectively without needing to reproduce all of the original input data and direct calculation steps.

However, none of this can 
