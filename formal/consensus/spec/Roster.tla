----------------------------- MODULE Roster -----------------------------
EXTENDS Naturals, Sequences, FiniteSets

\* # S2, clause 1: source of the next BFT roster
\*
\* The caller supplies the snapshot named by the TFC at height H-1. The map
\* contains stake aggregates keyed by exact PoW block hash. Each roster entry
\* is [key |-> identity, power |-> natural number]. An absent map entry is
\* unavailable. An empty sequence or entries with zero power have no stake.
\*
\* This predicate checks the source and the empty-stake carry-forward before
\* slash-fork exclusions, ordering and the active-roster cap. Those later
\* transformations are separate obligations. Neither local fin nor best is
\* an input: two nodes with the same decided TFC and stake data must choose
\* the same source even when their local views differ.
PositiveStake(roster) ==
    SelectSeq(roster, LAMBDA member : member.power > 0)

RosterSource(parentSnapshot, stakesByBlock, previous, ready, selected) ==
    IF parentSnapshot \in DOMAIN stakesByBlock
    THEN LET stakes == PositiveStake(stakesByBlock[parentSnapshot])
         IN IF stakes # <<>>
            THEN /\ ready
                 /\ selected = stakes
            ELSE IF PositiveStake(previous) # <<>>
                 THEN /\ ready
                      /\ selected = previous
                 ELSE /\ ~ready
                      /\ selected = <<>>
    ELSE /\ ~ready
         /\ selected = <<>>

\* # S2, clause 1: slash-fork exclusions (VR2, EX1 and EX4)
\*
\* Each rule names one key, its first excluded BFT height and its PoW activation.
\* A key stays excluded while any rule covers it. Only the previous TFC's
\* snapshot can end the exclusion, even when VR1 carried the stakes forward.
\* This checks membership and power before hot-key checks, ranking and the cap.
SlashEligible(height, snapshotHeight, rules, stakes, eligible) ==
    LET excluded == {rule.key : rule \in
            {r \in rules : /\ ~r.powOnly
                           /\ r.start <= height
                           /\ snapshotHeight < r.activation}}
    IN eligible = SelectSeq(stakes, LAMBDA member : member.key \notin excluded)

\* # VR2, hot keys (draft only)
\*
\* Inputs are the bootstrap keys and validated rotations on one decided chain.
\* One rotation per finalizer per height is assumed. A rotation in the TFC at H
\* first applies to H+1. No round within H can use it.
KeysAt(height, bootstrap, rotations) ==
    LET past == {r \in rotations : r.height < height}
        keys == DOMAIN bootstrap \cup {r.cold : r \in past}
    IN [k \in keys |->
         LET updates == {r \in past : r.cold = k}
         IN IF updates = {} THEN bootstrap[k]
            ELSE (CHOOSE r \in updates : \A u \in updates : u.height <= r.height).hot]

WithVotingKeys(stakes, keys, qualified) ==
    qualified = SelectSeq(stakes, LAMBDA member : member.key \in DOMAIN keys)

\* # VR3, ranking and voting power
\*
\* keyOrder contains finalizer identities in increasing big-endian key order.
\* The ranked sequence preserves every eligible identity and its entire stake.
\* Greater stake comes first. Equal stakes are ordered by descending key.
Members(rows) == {rows[i] : i \in DOMAIN rows}

RanksBefore(a, b, keyOrder) ==
    LET position(k) == CHOOSE i \in DOMAIN keyOrder : keyOrder[i] = k
    IN \/ a.power > b.power
       \/ /\ a.power = b.power
          /\ position(a.key) > position(b.key)

VotingRoster(qualified, keyOrder, cap, ranked, active) ==
    /\ cap > 0
    /\ Len(keyOrder) = Cardinality(Members(keyOrder))
    /\ Len(qualified) = Cardinality({m.key : m \in Members(qualified)})
    /\ \A m \in Members(qualified) : m.power > 0 /\ m.key \in Members(keyOrder)
    /\ Len(ranked) = Len(qualified)
    /\ Members(ranked) = Members(qualified)
    /\ \A i \in 2..Len(ranked) : RanksBefore(ranked[i-1], ranked[i], keyOrder)
    /\ active = IF Len(ranked) <= cap THEN ranked ELSE SubSeq(ranked, 1, cap)

\* # VR4 and VR5
\*
\* A height has one roster, even if PoW advances or a new round begins. Each
\* attached engine and the host checking the decision must use that exact list.
\* No voters means no engine with a voting configuration and no new decision.
\* The caller starts at height 1. Genesis is derived without a vote.
FrozenRoster(active, installed, decided, used) ==
    /\ \A i \in DOMAIN installed : installed[i] = active
    /\ decided => used = active
    /\ active = <<>> => (installed = <<>> /\ ~decided)

\* An empty roster can certify only genesis. The caller checks the TFC identity,
\* the height field and the precommit bit before this rule applies.
EmptyCertificate(height, round, signatures, accepted) ==
    accepted = (height = 0 /\ round = 0 /\ signatures = 0)
===========================================================================
