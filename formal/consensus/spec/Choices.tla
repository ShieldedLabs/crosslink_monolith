------------------------------ MODULE Choices -------------------------------
EXTENDS Voting

\* # Tenderlink. Proposals, votes, locks and decisions at one height
\*
\* Compare the choices that a finalizer actually makes with its inputs.
\* Zero means no value (or a nil vote). Round zero is a real round.
\* A fresh proposal has no prior round. A re-proposal advertises one.
\* "valid" is the host's answer about the block. "yes" is its answer to
\* whether this node will vote for that block now. A decision needs only valid.
\* The roster is ordered from seat 1. Quorum and Signers come from Voting.

\* ## Rule 2. A proposer proposes its valid value again if it would vote for it.
\* Otherwise it proposes a fresh value. Its lock and valid value stay.
\* "order" is the height's draw of all seats by stake, each once. It is an
\* input here, and it repeats every Len(order) rounds.
Proposer(order, round) == order[1 + (round % Len(order))]

ProposalChoice(order, round, me, last, yes, p) ==
    /\ p.signer = me /\ me = Proposer(order, round)
    /\ p.round = round /\ p.value # 0
    /\ IF last.value = 0 \/ ~yes THEN p.fresh
       ELSE /\ ~p.fresh /\ p.prior = last.round /\ p.prior < round
            /\ p.value = last.value

\* ## A certificate has distinct signers for one value, round and phase.
\* The enclosing height and authenticity of each vote are input assumptions.
Certificate(weights, phase, p, cert) ==
    LET votes == Ballots(cert.votes)
    IN /\ cert.value = p.value /\ p.value # 0
       /\ cert.round = p.round /\ cert.phase = phase
       /\ Cardinality(Signers(votes)) = Len(cert.votes)
       /\ Signers(votes) \subseteq DOMAIN weights
       /\ \A v \in votes :
              v.phase = phase /\ v.round = p.round /\ v.value = p.value
       /\ Quorum(weights, Signers(votes))

\* ## Rules 3 and 4. May the node cast this prevote?
\* A conflicting lock excludes a fresh proposal. It excludes a re-proposal
\* only when the lock is newer than the certificate for that proposal.
\* Waiting for the voting policy or for a certificate can end in a nil vote
\* on timeout. These predicates check issued votes, not how long a node waits.
Conflict(lock, p) == lock.value # 0 /\ lock.value # p.value

VoteChoice(p, excluded, yes, expired, vote) ==
    /\ p.value # 0
    /\ IF expired THEN vote = 0
       ELSE IF p.checking THEN FALSE
       ELSE IF ~p.valid \/ excluded THEN vote = 0
       ELSE yes /\ vote = p.value

FreshPrevote(p, lock, yes, expired, vote) ==
    /\ p.fresh
    /\ VoteChoice(p, Conflict(lock, p), yes, expired, vote)

ReproposalPrevote(weights, p, proof, lock, yes, expired, vote) ==
    /\ ~p.fresh /\ p.prior < p.round
    /\ p.justified = Certificate(weights, "V", [value |-> p.value, round |-> p.prior], proof)
    \* The ZIP's validity rule calls for an immediate nil on a negative
    \* answer, even if the certificate is still missing. Only a valid
    \* re-proposal waits for the certificate.
    /\ IF p.justified \/ ~p.valid
       THEN VoteChoice(p, Conflict(lock, p) /\ lock.round > p.prior, yes, expired, vote)
       ELSE expired /\ vote = 0

\* ## Rule 7. A quorum of prevotes can change both the valid value and the lock.
\* During the prevote step, take the lock and precommit even if our own
\* prevote was nil. During the precommit step, update the valid value only.
\* An observer without a seat records the state but cannot cast a vote.
AdoptValue(weights, step, p, member, yes, counted, cert, before, after) ==
    LET current == [value |-> p.value, round |-> p.round]
    IN /\ step \in {"Prevote", "Precommit"} /\ p.valid /\ p.body = p.value
       /\ member => yes
       /\ before.valid.value = 0 \/ before.valid.round < p.round
       /\ Certificate(weights, "V", p, cert)
       /\ Ballots(cert.votes) \subseteq Ballots(counted)
       /\ after.valid = current
       /\ IF step = "Prevote"
          THEN /\ after.lock = current /\ ~before.pc.present
               /\ after.pc.present = member
               /\ member => after.pc.value = p.value
          ELSE /\ after.lock = before.lock /\ after.pc = before.pc

\* ## Rule 8. Precommitting nil never changes the lock or valid value.
NilPrecommit(weights, step, round, counted, expired, before, after) ==
    LET nil == {v \in Ballots(counted) :
                v.round = round /\ v.phase = "V" /\ v.value = 0}
    IN /\ step = "Prevote" /\ ~before.pc.present
       /\ expired \/ Quorum(weights, Signers(nil))
       /\ after.pc.present /\ after.pc.value = 0
       /\ after.valid = before.valid /\ after.lock = before.lock

\* ## Rule 12. The proposal and certificate can come from any round.
\* Match the body to the proposal and every precommit to that proposal.
\* Neither an earlier local lock nor local voting policy can veto a decision.
Decision(order, weights, p, cert) ==
    /\ p.signer = Proposer(order, p.round)
    /\ p.fresh \/ p.prior < p.round
    /\ p.valid /\ p.body = p.value
    /\ Certificate(weights, "C", p, cert)
=============================================================================
