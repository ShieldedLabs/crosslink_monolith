-------------------------- MODULE InitialFinality --------------------------
EXTENDS Naturals

\* Rule L3, from genesis until the first L1 update. "-" means unset.
\* blockAtH1 identifies the ancestor at height h1 of the selected best tip.
\* Start with no fin. On first reaching h2, finalize that exact ancestor.
\* Replacing the activation block does not replace the initial marker.
InitialFinality(bestHeight, h2, blockAtH1, previous, fin) ==
    IF previous # "-" THEN fin = previous
    ELSE IF bestHeight < h2 THEN fin = "-"
    ELSE /\ blockAtH1 # "-"
         /\ fin = blockAtH1
============================================================================
