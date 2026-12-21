---------------------------- MODULE ForkChoice ----------------------------
EXTENDS Finality

\* A small tree of valid blocks. Letters stand for distinct block hashes.
\* G is a common anchor after activation, with fin already set to G.
\* A row gives the parent, added work and snapshot of the cited TFC.
\* "-" abstracts the absence of a pointer. Only A and B can be cited.
\* The BFT decisions are inputs. A node need not see the proposer's tip.
\*
\* G -- A -- B -- C -- D -- E
\* |    |    +--- X -- Y -- Z
\* |    +--- U -- V -- W
\* +--- R -- S -- T

Block(parent, work, snapshot) ==
    [parent |-> parent, work |-> work, snapshot |-> snapshot]

Tree ==
    [G |-> Block("G", 0, "-"),
     A |-> Block("G", 1, "-"),
     B |-> Block("A", 1, "-"),
     C |-> Block("B", 1, "-"),
     D |-> Block("C", 1, "A"),
     E |-> Block("D", 1, "B"),
     X |-> Block("B", 1, "A"),
     Y |-> Block("X", 1, "A"),
     Z |-> Block("Y", 2, "A"),
     U |-> Block("A", 1, "-"),
     V |-> Block("U", 2, "-"),
     W |-> Block("V", 3, "-"),
     R |-> Block("G", 1, "-"),
     S |-> Block("R", 3, "-"),
     T |-> Block("S", 4, "-")]

CONSTANTS Sigma, ReorgLimit, Fault
ASSUME /\ Sigma \in 1..2
       /\ ReorgLimit \in Nat
       /\ Fault \in {"None", "HeightOnly", "SideChain", "TieSwitch", "FreezeBest", "FreezeFin"}

VARIABLES seen, best, fin, last

\* Reconstruct the selected chain from parent links, including its root.
RECURSIVE Path(_), Work(_)
Path(b) ==
    IF b = "G" THEN <<"G">> ELSE Append(Path(Tree[b].parent), b)
Work(b) ==
    IF b = "G" THEN 0 ELSE Work(Tree[b].parent) + Tree[b].work
Height(b) == Len(Path(b)) - 1

\* Walk back the two tips until they meet. A fork at fin is permitted.
RECURSIVE Common(_, _)
Common(a, b) ==
    IF a = b THEN a
    ELSE IF Height(a) >= Height(b) THEN Common(Tree[a].parent, b)
    ELSE Common(a, Tree[b].parent)

\* F2 restricts fork choice to chains containing fin. The modeled
\* node preserves the current tip on a tie and observes the reorg limit.
\* HeightOnly deliberately substitutes the new tip for the fork point.
SwitchTo(b) ==
    LET fork == Common(best, b)
        floorTest == IF Fault = "HeightOnly" THEN Height(b) ELSE Height(fork)
    IN  /\ Fault # "FreezeBest"
        /\ Work(b) > Work(best) \/ (Fault = "TieSwitch" /\ Work(b) = Work(best))
        /\ Height(best) - Height(fork) <= ReorgLimit
        /\ floorTest >= Height(fin)

\* L1. Find the common ancestor of the cited snapshot and the block
\* Sigma steps behind the tip. A missing pointer produces no update.
Advance(tip) ==
    LET snapshot == Tree[tip].snapshot
    IN IF snapshot = "-" \/ Fault = "FreezeFin" THEN fin
       ELSE LET buried == Path(tip)[Len(Path(tip)) - Sigma]
                candidate == Common(snapshot, buried)
            IN IF Height(candidate) > Height(fin) THEN candidate ELSE fin

Init ==
    /\ seen = {"G"}
    /\ best = "G"
    /\ fin = "G"
    /\ last = [tip |-> "G", marker |-> "G", arrival |-> "G"]

\* An observation is one complete update. Explore every parent-first
\* arrival order, including blocks on branches the node declines to follow.
\* SideChain deliberately updates fin even for a losing side branch.
Receive(b) ==
    /\ Tree[b].parent \in seen
    /\ last' = [tip |-> best, marker |-> fin, arrival |-> b]
    /\ seen' = seen \cup {b}
    /\ best' = IF SwitchTo(b) THEN b ELSE best
    /\ fin' = IF best' = b \/ Fault = "SideChain" THEN Advance(b) ELSE fin

Next ==
    IF seen = DOMAIN Tree THEN UNCHANGED <<seen, best, fin, last>>
    ELSE \E b \in (DOMAIN Tree) \ seen : Receive(b)

\* The check observes the result. Neither action calls the specification.
F1 == FinalizedPrefix(Path(best), fin)

\* G never arrives. The initial state has no transition to check.
\* The bounded example keeps the incumbent on an equal-work arrival.
F2 ==
    last.arrival = "G" \/
    BestChain(Path(last.tip), Path(last.arrival), Work(last.arrival) > Work(last.tip),
              last.marker, ReorgLimit, best)

\* This model assumes active BFT. Participation explores conflicts.
L1 ==
    LET active == [prior |-> "-", path |-> <<>>, confirmed |-> <<>>, limit |-> ReorgLimit]
    IN last.arrival = "G" \/
       LocalFinality(last.tip, Path(best), Tree[best].snapshot, Sigma, last.marker, fin, active)
===========================================================================
