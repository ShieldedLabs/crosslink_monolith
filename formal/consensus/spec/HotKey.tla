------------------------------- MODULE HotKey -------------------------------
EXTENDS Naturals

(* Context after burns and earlier accepted actions. Certificate identity,
   network, scheme and signature validity are supplied premises. *)
HasStake(activeBond, bankPositive) == activeBond \/ bankPositive
NewerVersion(inForce, proposed) == IF inForce = <<>> THEN TRUE ELSE proposed > inForce[1]
PublishAllowed(inForce, proposed, activeBond, bankPositive) ==
    NewerVersion(inForce, proposed) /\ HasStake(activeBond, bankPositive)
InstalledVersion(inForce, proposed, accepted) == IF accepted THEN <<proposed>> ELSE inForce
ContextAdmission(a) ==
    /\ a.accepted = PublishAllowed(a.before, a.proposed, a.active, a.bank)
    /\ a.after = InstalledVersion(a.before, a.proposed, a.accepted)
=============================================================================
