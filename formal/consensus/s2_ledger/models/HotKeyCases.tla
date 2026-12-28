------------------------------ MODULE HotKeyCases ------------------------------
EXTENDS HotKey
VARIABLE before, proposed, active, bank
vars == <<before, proposed, active, bank>>
Init == /\ before \in {<<>>, <<0>>, <<1>>, <<2>>, <<3>>}
        /\ proposed \in 0..4
        /\ active \in BOOLEAN /\ bank \in BOOLEAN
Next == UNCHANGED vars

(* Enumerate expected admitted versions independently for the finite classes. *)
LegalVersions == CASE before = <<>> -> 0..4
                  [] before = <<0>> -> 1..4
                  [] before = <<1>> -> 2..4
                  [] before = <<2>> -> 3..4
                  [] before = <<3>> -> {4}
ContextualPublication ==
    PublishAllowed(before, proposed, active, bank) =
        (proposed \in LegalVersions /\ <<active, bank>> # <<FALSE, FALSE>>)
RefusedStatePreserved ==
    ~PublishAllowed(before, proposed, active, bank) =>
        InstalledVersion(before, proposed, FALSE) = before
AcceptedVersionInstalled ==
    PublishAllowed(before, proposed, active, bank) =>
        InstalledVersion(before, proposed, TRUE) = <<proposed>>
=============================================================================
