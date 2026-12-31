--------------------------- MODULE RepairParts ------------------------------
EXTENDS Naturals, FiniteSets
CONSTANT Fault
\* Decisions 7/8: separate conditional service model for one evidence object.
\* Assumptions: after stabilization an honest retained source has the missing
\* body, complete applicable verification succeeds, and each enabled stage is
\* weakly fair. No bound on elapsed time or number of intervening stutters is
\* assumed. These are environment/service premises, not runtime measurements.
\* Implementation duties modeled here: preserve verified parts within the two-part
\* limit, fetch what is missing, validate complete applicable evidence, then
\* process before authority or repair credit. No measured seconds are supplied.
\* This model does not select compatibility/activation policy (#6).
VARIABLES stable, parts, fetchWanted, rawBody, completeValidation,
          partsProcessed, mayVote, mayDecide, repairCredit, ackSeen
partVars == <<stable, parts, fetchWanted, rawBody, completeValidation,
              partsProcessed, mayVote, mayDecide, repairCredit, ackSeen>>
PartsInit == /\ stable = FALSE /\ parts = {"Votes"}
             /\ fetchWanted = FALSE /\ rawBody = FALSE
             /\ completeValidation = FALSE /\ partsProcessed = FALSE
             /\ mayVote = FALSE /\ mayDecide = FALSE
             /\ repairCredit = FALSE /\ ackSeen = FALSE
Stabilize == /\ ~stable /\ stable' = TRUE
             /\ UNCHANGED <<parts, fetchWanted, rawBody, completeValidation,
                            partsProcessed, mayVote, mayDecide, repairCredit, ackSeen>>
FetchMissing == /\ "Body" \notin parts /\ ~fetchWanted /\ Fault # "NoFetch"
                /\ fetchWanted' = TRUE
                /\ UNCHANGED <<stable, parts, rawBody, completeValidation,
                               partsProcessed, mayVote, mayDecide, repairCredit, ackSeen>>
Receipt == /\ stable /\ fetchWanted /\ ~rawBody /\ "Body" \notin parts
           /\ Fault # "NoReceipt" /\ rawBody' = TRUE
           /\ UNCHANGED <<stable, parts, fetchWanted, completeValidation,
                          partsProcessed, mayVote, mayDecide, repairCredit, ackSeen>>
VerifyParts == /\ stable /\ rawBody /\ ~completeValidation
               /\ Fault # "NoVerification"
               /\ parts' = parts \cup {"Body"} /\ completeValidation' = TRUE
               /\ UNCHANGED <<stable, fetchWanted, rawBody, partsProcessed,
                              mayVote, mayDecide, repairCredit, ackSeen>>
ProcessParts == /\ stable /\ completeValidation /\ ~partsProcessed
                /\ Fault # "NoProcessing"
                /\ partsProcessed' = TRUE /\ mayVote' = TRUE
                /\ mayDecide' = TRUE /\ repairCredit' = TRUE
                /\ UNCHANGED <<stable, parts, fetchWanted, rawBody,
                               completeValidation, ackSeen>>
\* Acknowledgement alone does not count as repaired evidence or authority.
Ack == /\ fetchWanted /\ ~ackSeen /\ ackSeen' = TRUE
       /\ repairCredit' = (repairCredit \/ Fault = "AckCredit")
       /\ UNCHANGED <<stable, parts, fetchWanted, rawBody, completeValidation,
                      partsProcessed, mayVote, mayDecide>>
\* Negative controls exercise losing verified parts and granting authority
\* based on partial evidence. Neither transition is implementation guidance.
DropParts == /\ Fault = "DropParts" /\ parts = {"Votes"}
             /\ parts' = {}
             /\ UNCHANGED <<stable, fetchWanted, rawBody, completeValidation,
                            partsProcessed, mayVote, mayDecide, repairCredit, ackSeen>>
PartialAuthority == /\ Fault = "PartialAuthority" /\ ~completeValidation
                    /\ mayVote' = TRUE /\ mayDecide' = TRUE
                    /\ UNCHANGED <<stable, parts, fetchWanted, rawBody, completeValidation,
                                   partsProcessed, repairCredit, ackSeen>>
PartsNext == Stabilize \/ FetchMissing \/ Receipt \/ VerifyParts \/ ProcessParts
             \/ Ack \/ DropParts \/ PartialAuthority \/ UNCHANGED partVars
PartsSpec == PartsInit /\ [][PartsNext]_partVars
             /\ WF_partVars(FetchMissing) /\ WF_partVars(Receipt)
             /\ WF_partVars(VerifyParts) /\ WF_partVars(ProcessParts)
RetainVerified == "Votes" \in parts
PartsBound == parts \subseteq {"Votes", "Body"} /\ Cardinality(parts) <= 2
CompleteAuthority == (mayVote \/ mayDecide \/ repairCredit) =>
                     (completeValidation /\ partsProcessed /\ parts = {"Votes", "Body"})
ConditionalFiniteDelivery == stable ~> partsProcessed
\* No unconditional progress follows if stabilization never occurs.
UnconditionalDelivery == <>partsProcessed
NoStableWitness == ~stable
NoFetchWitness == ~fetchWanted
NoCompletePartsWitness == ~partsProcessed
NoAckWithoutCreditWitness == ~(ackSeen /\ ~repairCredit)
=============================================================================
