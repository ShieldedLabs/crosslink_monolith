------------------------ MODULE ImageValidation ------------------------

\* P-067. Only the absence of both files means there is no saved state.
\* The image header must match the configured key and expected size.
\* Ignore a torn journal and apply a complete matching journal first.
\* intact describes the resulting payload, including the body checksums.
ImageAdmission(header, journal, intact, result) ==
    IF header = "Absent" /\ journal = "Absent"
    THEN result = "Empty"
    ELSE IF header = "Ours" /\ journal \in {"Absent", "Torn", "Ours"} /\ intact
         THEN result = "Load"
         ELSE result = "Reject"
========================================================================
