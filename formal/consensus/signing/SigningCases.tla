-------------------------- MODULE SigningCases --------------------------
EXTENDS Signing
VARIABLE sample
Next == UNCHANGED sample

\* Compare pairs of choices for a single key. A changed height, round
\* or phase permits a different choice under SignOnce alone.
Votes == [height : 1..2, round : 0..1, phase : {"V", "C"},
          signer : {0}, value : {"A", "B", "-"}]
VoteInit == sample \in Votes
ChoicePairs ==
    \A v \in Votes :
        SignOnce({sample, v}) =
            (sample.value = v.value \/ sample.height # v.height
             \/ sample.round # v.round \/ sample.phase # v.phase)

\* Stage an intention, then a signed record. Deliberately vary the
\* checkpoint, lock, signature and proposed vote independently.
Context == [config |-> "K", height |-> sample.height, round |-> sample.round, lock |-> "-"]
Image(intents, own) ==
    [config |-> "K", height |-> sample.height, round |-> sample.round,
     lock |-> "-", intents |-> intents, own |-> own]
Empty == Image(<<>>, <<>>)
Intent == Image(<<sample>>, <<>>)
Record == <<[vote |-> sample, digest |-> "sig"]>>
Written == Image(<<sample>>, Record)
CheckpointCases ==
    /\ ~WriteBeforeSigning(Empty, Context, sample)
    /\ ~WriteBeforeSigning(Intent, [Context EXCEPT !.lock = "L"], sample)
    /\ ~WriteBeforeSigning(Intent, [Context EXCEPT !.config = "J"], sample)
    /\ ~PersistBeforePublication(Intent, sample, "sig")
    /\ ~PersistBeforePublication(Image(<<>>, Record), sample, "sig")
    /\ ~PersistBeforePublication(Written, sample, "other")
    /\ \A v \in Votes :
        /\ WriteBeforeSigning(Intent, Context, v) = (v = sample)
        /\ PersistBeforePublication(Written, v, "sig") = (v = sample)
    \* P-061. When both phases share a checkpoint, each call needs its own
    \* matching intent. The two choices can differ, including a nil vote.
    /\ \A v \in Votes :
        (v.height = sample.height /\ v.round = sample.round /\ v.phase # sample.phase) =>
            \A request \in Votes :
                WriteBeforeSigning(Image(<<sample, v>>, <<>>), Context, request)
                    = (request \in {sample, v})
    /\ \A saved, restored \in {Empty, Intent, Written} :
        RestoreChoices(saved, restored) =
            (Len(saved.intents) = Len(restored.intents) /\ Len(saved.own) = Len(restored.own))
    /\ ~RestoreChoices(Written, [Written EXCEPT !.lock = "L"])

\* Compare P-064 with a numbering of the four positions in Votes.
\* A failed write that retained the old bytes never retires that position.
Rank(v) == 2 * v.height + v.round
RetirementCases ==
    \A v \in Votes, action \in {"Call", "Signed"} :
        LET request == [kind |-> action, vote |-> v]
            saved == [kind |-> "Persist", image |-> sample]
        IN  /\ \A k \in {"Persist", "Applied"} :
                NoRetiredSigning(<<[saved EXCEPT !.kind = k], [kind |-> "Restore"], request>>)
                    = (Rank(v) >= Rank(sample))
            /\ NoRetiredSigning(<<request, saved>>)
            /\ NoRetiredSigning(<<[kind |-> "Retained"], request>>)
            /\ NoRetiredSigning(<<saved, [kind |-> "Publish", vote |-> v]>>)

\* Compare P-068 with a two-state monitor for every four-event history,
\* including repeated errors, recovery and a second failure.
ErrorInit == sample \in [1..4 -> {"WriteError", "Restore", "Call", "Signed", "Publish", "Persist"}]
RECURSIVE Accept(_, _)
Accept(i, stopped) ==
    IF i > 4 THEN TRUE
    ELSE CASE sample[i] = "WriteError" -> Accept(i+1, TRUE)
           [] sample[i] = "Restore" -> Accept(i+1, FALSE)
           [] sample[i] = "Persist" -> Accept(i+1, stopped)
           [] OTHER -> ~stopped /\ Accept(i+1, stopped)
ErrorSequences ==
    StopOnWriteError([i \in 1..4 |-> [kind |-> sample[i]]]) = Accept(1, FALSE)
==========================================================================
