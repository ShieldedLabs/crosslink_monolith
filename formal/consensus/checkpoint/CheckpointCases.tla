------------------------- MODULE CheckpointCases -------------------------
EXTENDS Naturals, Checkpoint

\* Two independently writable regions. A journal maps changed regions to
\* their replacement bytes. An incomplete journal is ignored on recovery.
Regions == 1..2
Images == [Regions -> {0, 1}]
Journals == UNION {[s -> {0, 1}] : s \in SUBSET Regions}
Empty == <<>>

VARIABLES old, proposed, disk, journal, phase

Apply(parts) ==
    [i \in DOMAIN disk |-> IF i \in parts THEN journal[i] ELSE disk[i]]
Recovered == Apply(DOMAIN journal)
Update == [i \in {j \in Regions : old[j] # proposed[j]} |-> proposed[i]]

\* Start either with no image or with any prior journal, including one
\* needed to finish a previous interrupted write. The caller sees "old".
Init ==
    /\ disk \in Images \cup {Empty}
    /\ journal \in (IF disk = Empty THEN {Empty} ELSE Journals)
    /\ old = Recovered
    /\ proposed \in Images
    /\ phase = "start"

\* Until sync completes, any subset of the image writes can survive.
\* The complete journal remains available throughout.
WriteImage(before, after) ==
    /\ phase = before
    /\ UNCHANGED journal
    /\ \/ /\ \E parts \in SUBSET DOMAIN journal : disk' = Apply(parts)
          /\ UNCHANGED phase
       \/ /\ disk' = Recovered
          /\ phase' = after

Next ==
    /\ UNCHANGED <<old, proposed>>
    /\ \/ /\ phase = "start" /\ disk = Empty
          /\ disk' = proposed /\ UNCHANGED journal
          /\ phase' = "installed"
       \/ /\ disk # Empty
          /\ WriteImage("start", "journal")
       \/ /\ phase = "journal"
          /\ UNCHANGED disk
          \* An interrupted overwrite can leave the prior journal in place
          \* (the current state), a torn journal, or the complete update.
          /\ \/ /\ journal' = Empty /\ UNCHANGED phase
             \/ /\ journal' = Update /\ phase' = "image"
       \/ WriteImage("image", "installed")
       \/ /\ phase \in {"installed", "confirmed"}
          /\ UNCHANGED <<disk, journal>>
          /\ phase' = "confirmed"

\* Crash at every reachable point, including after the caller gets success.
CrashRecovery == AtomicCheckpoint(old, proposed, phase = "confirmed", Recovered)
==========================================================================
