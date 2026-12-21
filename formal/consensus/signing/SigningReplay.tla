-------------------------- MODULE SigningReplay --------------------------
EXTENDS Signing
CONSTANT Cases
VARIABLE index
Init == index = 1
Next == IF index = Len(Cases) THEN UNCHANGED index ELSE index' = index + 1

Events == Cases[index]
At(kind) == {i \in DOMAIN Events : Events[i].kind = kind}

\* The test backend alone knows whether a failed write took effect.
\* Applied means it installed new bytes. Retained leaves the last image
\* in place. Neither outcome permits the failed engine to continue.
Images == At("Persist") \cup At("Applied")
Latest(i) ==
    CHOOSE j \in Images : j < i /\ \A k \in Images : k < i => k <= j

TerminalErrors == StopOnWriteError(Events)

RetiredVotes == NoRetiredSigning(Events)

AuthorizedCalls ==
    \A i \in At("Call") :
        WriteBeforeSigning(Events[Latest(i)].image, Events[i].image, Events[i].vote)

RecoveredImage ==
    \A i \in At("Restore") : RestoreChoices(Events[Latest(i)].image, Events[i].image)

ConsistentSignatures ==
    SignOnce({Events[i].vote : i \in At("Signed")})

\* Each test starts with an empty backend, so we also expect to see
\* the signer produce the exact record at least once before publication.
DurablePublications ==
    \A i \in At("Publish") :
        LET e == Events[i]
        IN  /\ PersistBeforePublication(Events[Latest(i)].image, e.vote, e.digest)
            /\ \E j \in At("Signed") :
                    j < i /\ Events[j].vote = e.vote /\ Events[j].digest = e.digest
==========================================================================
