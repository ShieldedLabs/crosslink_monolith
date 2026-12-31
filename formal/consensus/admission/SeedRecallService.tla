------------------------ MODULE SeedRecallService ------------------------
EXTENDS Naturals

\* Desired synthetic schedule, not an implemented reservation policy.
\* Capacity four: one retained unit each for ordinary and finalizer service,
\* plus a two-unit seed place initially borrowed by the ordinary class.
\* One opportunity recalls one unit, admits one seed stage, or serves one
\* class. No arrivals, STP behavior, wall-clock deadline or bytes are modeled.
CONSTANTS RecallEnabled, PreserveFloors
ASSUME /\ RecallEnabled \in BOOLEAN /\ PreserveFloors \in BOOLEAN
Stages == {"Pending", "Outbound"}
Classes == {"Ordinary", "Finalizer"}
Bound == 8
VARIABLES ordinary, finalizer, seedStage, served, turns
vars == <<ordinary, finalizer, seedStage, served, turns>>
Init == /\ ordinary = [s \in Stages |-> 3]
        /\ finalizer = [s \in Stages |-> 1]
        /\ seedStage = "Absent"
        /\ served = {}
        /\ turns = 0
Active == IF seedStage = "Absent" THEN "Pending" ELSE "Outbound"
Free(s) == 4 - ordinary[s] - finalizer[s]
Recall == /\ turns < Bound /\ seedStage # "Outbound"
          /\ RecallEnabled /\ Free(Active) < 2
          /\ IF PreserveFloors
                THEN /\ ordinary[Active] > 1
                     /\ ordinary' = [ordinary EXCEPT ![Active] = @ - 1]
                     /\ UNCHANGED finalizer
                ELSE /\ finalizer[Active] > 0
                     /\ finalizer' = [finalizer EXCEPT ![Active] = @ - 1]
                     /\ UNCHANGED ordinary
          /\ turns' = turns + 1
          /\ UNCHANGED <<seedStage, served>>
Admit == /\ turns < Bound /\ seedStage # "Outbound"
         /\ Free(Active) >= 2
         /\ seedStage' = Active
         /\ turns' = turns + 1
         /\ UNCHANGED <<ordinary, finalizer, served>>
Serve == /\ turns < Bound /\ seedStage = "Outbound" /\ served # Classes
         /\ \E c \in Classes \ served : served' = served \cup {c}
         /\ turns' = turns + 1
         /\ UNCHANGED <<ordinary, finalizer, seedStage>>
\* Service marks a retained record processed, without replenishment/removal.
Wait == /\ turns < Bound
        /\ ((seedStage = "Outbound" /\ served = Classes)
            \/ (seedStage # "Outbound" /\ Free(Active) < 2
                /\ (~RecallEnabled \/ (~PreserveFloors /\ finalizer[Active] = 0))))
        /\ turns' = turns + 1
        /\ UNCHANGED <<ordinary, finalizer, seedStage, served>>
Done == turns = Bound /\ UNCHANGED vars
Next == Recall \/ Admit \/ Serve \/ Wait \/ Done
Spec == Init /\ [][Next]_vars
TypeOK == /\ ordinary \in [Stages -> 0..3]
          /\ finalizer \in [Stages -> 0..1]
          /\ seedStage \in {"Absent", "Pending", "Outbound"}
          /\ served \subseteq Classes /\ turns \in 0..Bound
          /\ \A s \in Stages : ordinary[s] + finalizer[s] +
              (IF seedStage = s THEN 2 ELSE 0) <= 4
ClassFloors == \A s \in Stages : ordinary[s] >= 1 /\ finalizer[s] >= 1
SeedBySix == turns = 6 => seedStage = "Outbound"
BothServedByEight == turns = Bound => served = Classes
=============================================================================
