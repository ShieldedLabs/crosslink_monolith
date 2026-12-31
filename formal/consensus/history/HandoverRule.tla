-------------------------- MODULE HandoverRule --------------------------
EXTENDS Naturals, Sequences

ArchiveEnd == 3
Target == ArchiveEnd + 1
Heights == 1..Target
Owner(h) == IF h <= ArchiveEnd THEN "Fetched" ELSE "Engine"
Admissible(n, h, source) ==
    /\ h = n + 1
    /\ h \in Heights
    /\ source = Owner(h)

======================================================================
