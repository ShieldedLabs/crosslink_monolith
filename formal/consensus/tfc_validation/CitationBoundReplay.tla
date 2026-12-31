--------------------- MODULE CitationBoundReplay ---------------------
EXTENDS ValidationReplay

(* TF4, with a non-null citation and other admission requirements satisfied.
   A node can read an immutable bound only after resolving the cited TFC. *)
CitationVerdict(height, bound) ==
    IF Len(bound) = 0 THEN "Defer"
    ELSE IF height < bound[1] THEN "Reject" ELSE "Accept"

ObservedCitation ==
    LET row == Rows[index]
    IN row.verdict = CitationVerdict(row.height, row.bound)
=====================================================================
