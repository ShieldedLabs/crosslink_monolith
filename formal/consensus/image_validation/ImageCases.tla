--------------------------- MODULE ImageCases ---------------------------
EXTENDS ImageValidation
VARIABLE row
Init == row \in [header : {"Absent", "Ours", "Foreign", "Damaged"},
                 journal : {"Absent", "Ours", "Foreign", "Torn"}, intact : BOOLEAN]
Next == UNCHANGED row

\* Test all three return values against an independent list of admissible inputs.
AdmissionCases ==
    LET allowed == {<<"Ours", j, TRUE>> : j \in {"Absent", "Torn", "Ours"}}
        load == <<row.header, row.journal, row.intact>> \in allowed
        empty == <<row.header, row.journal>> = <<"Absent", "Absent">>
        accepts(r) == ImageAdmission(row.header, row.journal, row.intact, r)
    IN  /\ accepts("Load") = load
        /\ accepts("Empty") = empty
        /\ accepts("Reject") = ~(load \/ empty)
========================================================================
