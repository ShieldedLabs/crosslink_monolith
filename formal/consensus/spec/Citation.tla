--------------------------- MODULE Citation ---------------------------
EXTENDS Finality

\* ## FC-S020. Retrieve the citation belonging to this exact block
\*
\* A pointer identifies the full certificate. Two quorums for one TFC
\* need not give the same pointer. "-" denotes an explicit null pointer.
\* "?" denotes unavailable data. Neither height nor current best is a
\* substitute for the block identity, even on the same branch.
ExactCitation(block, bound, available, owner, pointer) ==
    /\ bound # "?"
    /\ IF available THEN owner = block /\ pointer = bound
       ELSE owner \in {block, "?"} /\ pointer = "?"

\* A read for local finality or a withdrawal uses the branch ending at
\* the requested block. An unavailable answer cannot certify a candidate.
\* 'snapshot' is taken independently from the TFC's first carried parent.
CitationCandidate(chain, pointer, snapshot, sigma, raw, result) ==
    IF pointer \in {"-", "?"} THEN raw = pointer /\ result = pointer
    ELSE IF snapshot = "?" THEN raw = "?" /\ result = "?"
    ELSE /\ Contains(chain, snapshot)
         /\ raw = snapshot
         /\ result = chain[Candidate(chain, snapshot, sigma)]
======================================================================
