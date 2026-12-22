----------------------- MODULE PointerHistory -----------------------
EXTENDS Naturals, Sequences

\* ## FC-S021. Branch-local histories of fat-pointer certificates
\*
\* These are the conditions a reviewer should check against the intended
\* protocol. The bounded model and trace checker live in separate files.
\* A leaf is the exact signed vote template, a bitmap in the cited height's
\* ordered voting roster, and the digest of its ordered signatures.
\* Digest and bitmap construction are checked in the trace implementation.
Null == [height |-> 999999, signers |-> "null"]
SameCertificate(a, b) == a = b
CitedHeight(leaf) == leaf.height

\* The first active PoW block starts an empty tree, then appends its citation
\* if non-null. A later block inherits its exact parent's history. Repeating
\* that parent's certificate leaves the tree unchanged. A different certificate
\* for the same TFC, a regression, or null after the first citation is invalid.
PoWStep(before, citation, after) ==
    IF citation = Null THEN
        /\ Len(before) = 0
        /\ after = before
    ELSE IF Len(before) = 0 THEN after = Append(before, citation)
    ELSE IF SameCertificate(citation, before[Len(before)]) THEN
        after = before
    ELSE /\ CitedHeight(citation) > CitedHeight(before[Len(before)])
         /\ after = Append(before, citation)

\* A decided TFC commits through the exact predecessor certificate in its
\* own body. The first v3 TFC may start from an empty tree. Subsequent v3
\* decisions must append precisely one predecessor in consecutive height order.
BFTStep(before, predecessor, after) ==
    /\ predecessor # Null
    /\ (IF Len(before) = 0 THEN TRUE
           ELSE CitedHeight(predecessor) = CitedHeight(before[Len(before)]) + 1)
    /\ after = Append(before, predecessor)

\* The two roots use different node domains. The PoW header commits through
\* ZIP 244's existing three-input construction. Its Crosslink input itself
\* commits to the PoW history and a zero terminator. The BFT root is a signed
\* TFC body field and follows the TFC's predecessor, including the signer set.
\* HLeaf and HNode are concrete domain-separated hashes in the implementation.
PoWCommitment(historyRoot, authRoot, pointerRoot) ==
    <<"ZcashBlockCommit", historyRoot, authRoot,
      <<"ZcashCLHistoryV1", pointerRoot, "ZERO_32">>>>
======================================================================
