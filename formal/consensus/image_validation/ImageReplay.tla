-------------------------- MODULE ImageReplay --------------------------
EXTENDS ImageValidation, Sequences
CONSTANT Cases
VARIABLE index
Init == index \in DOMAIN Cases
Next == UNCHANGED index
ValidatedImages ==
    LET r == Cases[index]
    IN ImageAdmission(r.header, r.journal, r.intact, r.result)
========================================================================
