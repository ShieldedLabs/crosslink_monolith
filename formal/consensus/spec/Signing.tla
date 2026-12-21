---------------------------- MODULE Signing ----------------------------
EXTENDS Naturals, Sequences

\* One signer and one roster per execution. A missing intent is absent
\* from the sequence. A vote for nil is present with value "-".
\* An image records the configuration, height, round, lock, intents and signed votes.

\* P-060 and P-061. Before each signer call, even when one operation
\* signs multiple votes, the latest durable checkpoint must already
\* authorize this exact vote and contain the current lock.
WriteBeforeSigning(saved, current, vote) ==
    /\ saved.config = current.config
    /\ saved.height = current.height
    /\ saved.round = current.round
    /\ saved.lock = current.lock
    /\ vote.height = saved.height
    /\ vote.round = saved.round
    /\ \E i \in DOMAIN saved.intents : saved.intents[i] = vote

\* P-062. Before handing a vote to the runtime, the latest checkpoint
\* must contain its intent and its signed record, even for retransmissions.
\* The trace identifies the signature by its digest.
PersistBeforePublication(saved, v, fingerprint) ==
    /\ v.height = saved.height
    /\ v.round = saved.round
    /\ \E i \in DOMAIN saved.intents : saved.intents[i] = v
    /\ \E i \in DOMAIN saved.own : saved.own[i] = [vote |-> v, digest |-> fingerprint]

\* P-063. Reopening the backend restores the choices and lock from the bytes that
\* actually survived, even when a write landed but returned an error.
RestoreChoices(saved, recovered) ==
    recovered = saved

\* P-064. Once a checkpoint lands, no later signer call or signature
\* may use a lower height, or an earlier round at that height.
\* Applied means the bytes landed despite a write error. Check every
\* earlier checkpoint across restarts. Replaying a vote is not signing.
NoRetiredSigning(events) ==
    \A i \in DOMAIN events :
        events[i].kind \in {"Persist", "Applied"} =>
            \A j \in DOMAIN events :
                (i < j /\ events[j].kind \in {"Call", "Signed"}) =>
                    LET saved == events[i].image
                        vote == events[j].vote
                    IN  \/ vote.height > saved.height
                        \/ (vote.height = saved.height /\ vote.round >= saved.round)

\* P-068. A write error ends this engine's authority, regardless of
\* whether the write took effect. Only recovery can permit another
\* signer call, signed vote or handoff to the runtime.
StopOnWriteError(events) ==
    \A i \in DOMAIN events :
        events[i].kind = "WriteError" =>
            \A j \in DOMAIN events :
                (i < j /\ events[j].kind \in {"Call", "Signed", "Publish"}) =>
                    \E k \in DOMAIN events : i < k /\ k < j /\ events[k].kind = "Restore"

\* P-026. Across the crash, two signatures for the same height, round
\* and phase must agree on the value. P-064 also limits when a retry is legal.
SignOnce(signed) ==
    \A a, b \in signed :
        (a.height = b.height /\ a.round = b.round /\ a.phase = b.phase)
        => a.value = b.value
========================================================================
