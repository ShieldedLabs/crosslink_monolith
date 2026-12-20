# What an accepted vote should mean

The subject of this review is one flat Crosslink certificate for one precommit. Recursion is excluded. The compact proof protocol, end-to-end security arguments and deployed verifier remain open. No privacy claim is required.

The proposed application rule is independent of a proof format. A public statement identifies one vote, the number of positions in an ordered roster, its commitment and a signer bitmap. A witness supplies that roster and a raw BLINCS-128 signature at each selected position. A position without a mark must have no signature. Every selected key must verify the very same vote. All members contribute to total stake.

`FlatSpec.ValidFatPointer` joins three requirements. The decoded fields obey the eligibility and stake rules. Rebuilding the ordered roster gives the published commitment. Finally, each position agrees with the bitmap and every required signature verifies. `FlatSpec.TrueStatement` says that at least one such witness exists.

A true statement, a party that can supply its witness and a party that owns a signing key are three different claims. The proposed extractor has to return the ordered roster and the signatures. It need never recover a secret key. Interpreting valid signatures as actual endorsements requires separate evidence about authorisation and key management.

## Caller checklist

1. Select the protocol version, permitted profile and complete parameter encoding from trusted local configuration before processing the proof.
2. Obtain the expected namespace, TFC hash, height and encoded round from the chain context. Match the whole vote byte for byte. Height zero is ineligible. Bit 31 of the round must be one for a precommit.
3. Obtain the expected roster length and commitment independently. A commitment carried by an untrusted sender cannot establish roster authority. Supply the exact statement, including the bitmap, to verification.
4. Check that each enrolled public key is eligible for its position. An equality check on the 48 public bytes cannot establish who controls a key or how it was generated.
5. Keep a lifetime signing record across copies of each signing key. The pinned BLINCS profile sets a limit of one billion signatures per key. Counting signatures on one vote does not enforce this requirement.
6. Require complete certificate verification before using the result. A roster offset, an accepting raw witness or an individual hash check is insufficient. Apply chain policy separately.

# Public bytes and counted stake

The statement occupies exactly 238 bytes. Offsets below start at zero and use half-open ranges. All unsigned integers use little-endian byte order. A valid length alone imposes no eligibility rule.

```
Bytes       Width    Meaning
[0, 32)       32     namespace identifier
[32, 64)      32     TFC hash
[64, 72)       8     height
[72, 76)       4     round with precommit flag
[76, 78)       2     roster length n
[78, 206)    128     signer bitmap
[206, 238)    32     roster commitment
```

There are 1 through 1,024 positions. Position `i` uses bit `i mod 8` in bitmap byte `i / 8`, counting the least significant bit first and using integer division. All bits at indices at or above `n` must be zero. Position `i` contributes at most once. Each stake is a positive unsigned 32-bit integer. The roster must have distinct public keys even among positions that did not sign.

If `T` is total stake and `S` is marked stake, strict quorum requires `3S > 2T`. Equivalently, the least allowed marked stake is `floor(2T / 3) + 1`. The maximum total is `1,024 × (2³² − 1)`. The proof bounds the scaled sums below `2⁶⁴`. The mathematical definition uses natural numbers.

## What can I check before seeing the roster?

For a 238-byte statement, `FlatContract.screen` checks the nonzero height, precommit bit, advertised count from 1 to 1,024 and all 1,024 bitmap positions. Require at least one in-range signer and reject any out-of-range bit. The proposed acceptance rule now makes the empty selection an unconditional rejection. It cannot contribute positive stake on any roster. This rule preserves every valid witness, even when the eventual proof protocol has a nonzero soundness error.

This test is exact for one limited question. Could any weighted example with this vote, length and bitmap be valid if we could choose the keys, stake and root? The proof constructs such an example whenever the check passes. The root on an actual chain is fixed independently. A header that passes can still accompany insufficient stake, a wrong root or invalid signatures.

`Caller.read` also compares the vote, roster length and commitment with values supplied by the caller. With a fixed bitmap, the comparison includes all of its bytes. With a submitted bitmap, the reader returns the unique bitmap from the actual statement. After screening, feed the same statement bytes to a verifier with an independently approved configuration. The proof relating these two policies to the authorisation experiment assumes that verification also succeeds.

## Signed examples at the boundary

Use the three distinct test keys in the Lean construction. Mark the first two, giving bitmap byte `0x03`. Generate both signatures from the signing equations for the same eligible vote. Rebuild the commitment for each roster.

```
Stakes       Marked / total      Test          Decision
1, 1, 1           2 / 3         6 > 6         reject
2, 1, 1           3 / 4         9 > 8         accept
```

The Lean theorem `FlatSpec.Boundary.two_thirds` proves both results for that constructed roster and any well-formed vote. A separate construction gives a fully signed example at every supported size, including 1,024. These symbolic witnesses use different, predictable values for each seed half and signing randomizer within a roster. Production key generation and signing require separate randomness and key-handling guarantees. A rejected witness by itself cannot prove that the public statement has no possible opening.

With one ordered roster, two strict quorums overlap in more than a third of total stake. Setting aside any set of positions whose combined stake is at most a third still leaves a shared position. Applying this fact to two committed rosters requires the same external length, the same root and the finite hash separation premise described below. The conclusion supplies a valid signature in each witness under the same key. The votes and signatures may coincide. It leaves accountability and finality policy to the caller.

## How few signatures can satisfy the stake rule?

Suppose exactly `k` of the `n` positions are marked. Give each marked position positive weight `w` and the others one unit each. The selected stake is `k × w` and the total is `k × w + (n − k)`. The quorum test reduces to a single inequality.

```
k × w > 2 × (n − k)
```

For one signer and 1,023 other members this becomes `w > 2,046`. At 2,046 the selected stake is exactly two thirds of 3,069. At 2,047 it exceeds two thirds of 3,070. This works even if the only marked bit is the last bit of the bitmap. The two stake assignments require their own roster commitments.

Lean proves this calculation for the signed example family. It also characterises all achievable selections across possible test rosters. The vote and length must be eligible, every marked position must be in range and at least one bit must be set. These conditions suffice when the example may choose its own roster and root. A verifier using a particular authoritative root must check the actual weights on that roster.

## The disclosed application example

The test interchange has two byte arrays. The first is exactly the 238-byte public statement. The second holds the full raw witness. It starts with the same first 206 public bytes followed by the number of rows in eight little-endian bytes. Each of the `n` ordered rows then carries the following fields.

```
8 bytes      key length, always 48
48 bytes     verification key
4 bytes      unsigned stake
1 byte       signature tag, either 0 or 1
if tag = 1
    8 bytes      signature length, always 6,656
    6,656 bytes  raw signature
```

All lengths and stakes are little-endian. The row tag must match the public bitmap. The witness omits the public root. Recompute it from the ordered keys and stakes and compare it to the statement. The two arrays together fix one decoded statement and witness if the check succeeds. A public statement on its own may have multiple possible witnesses.

`FlatSpec.Disclosed.checkArrays_iff` applies to all input arrays, including malformed files. The decoder consumes the full batch. For a valid vote with `k` signatures its length is `214 + 61n + 6664k` bytes. With two of three positions signing this is 13,725 bytes. The largest valid batch is 6,886,614 bytes when all 1,024 positions sign. A Lean theorem establishes that this bound is attainable.

`FlatSpec.Disclosed.exists_iff` links the application truth predicate in the security experiments to the existence of an accepted pair of buffers. The signatures are present in the batch. A compact verifier needs a separate proof of how it reaches a decision without those bytes. The Rust test adapter and file I/O are outside the Lean theorem.

## The v3 roster admission pilot

The pilot reads a separate proof buffer of at most 1,048,576 bytes. It begins with `n` rows of 52 bytes. A row contains a 48-byte key followed by four bytes of stake. After these rows the format reserves 80 bytes per marked position. For `k` signers, success returns the exact offset `52n + 80k`.

In the three-member example with two marked positions, success needs at least 316 proof bytes. For all 1,024 positions signing, the roster ends at byte offset 53,248. The offset after the reserved hints is 135,168. This may equal the proof length. Additional bytes up to the envelope limit can follow. The decision checks lengths, distinct keys, positive stakes, bitmap bounds and quorum. Of the vote fields, only the nonzero height condition and the precommit bit affect admission. The namespace, TFC hash, lower 31 round bits and claimed commitment remain opaque. The contents of hints and subsequent proof bytes are unauthenticated. The result says nothing about which bytes the machine reads.

The independent Lean function returns `none` or `some offset`. The extracted Rust function returns zero or a positive offset. `Admission.typed` connects each result to the same typed rules on arbitrary representable input buffers. `Admission.agree` derives their agreement. Neither function is a complete verifier. The pilot preserves a v3 layout without requiring the next protocol to adopt it.

## What does the caller receive?

For a proof with `m` bytes, the pilot also returns three borrowed regions. The left boundary is inclusive and the right boundary is exclusive.

* Roster `[0, 52n)`. These bytes encode an admissible ordered roster. Its root is still unchecked.
* Hints `[52n, 52n + 80k)`. Each marked position has 80 reserved bytes. Their contents still need checking.
* Remaining proof `[52n + 80k, m)`. Every remaining byte is returned in order. This region can be empty.

The Lean reader takes the roster first, then separates the hints from the rest. The Rust reader sets the remaining proof aside first, then separates the roster from the hints. `Admission.admit_agrees` proves that these two computations agree on every byte, including where each region begins and ends. `Admission.admit_typed` also proves the converse. Any decomposition satisfying the typed admission rules yields exactly those three regions. On rejection there is no admissible offset.

Compare [two checks on the same statement](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/full). The signed fixture has 53,248 roster bytes and 81,920 reserved hint bytes. The opaque suffix case adds six bytes to the smallest successful prefix. The length and contents of this suffix are preserved unchanged. A recipient must still verify the full certificate.

## Which roster did the signatures cover?

The raw batch and the compact proof have different layouts. The batch interleaves member records with signature fields. The compact proof puts all keys and stakes first. A reviewer with both files can ask a narrower question than whether the full proof verifies. Do both files refer to the same members in the same order?

[APP-12](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-12) describes this diagnostic. Check the caller’s expected vote, roster size, root and bitmap policy. Decode the signed batch, check all signatures and rebuild the ordered member list. Admit the proof prefix. Compare the 52 bytes per member directly.

For a fixed statement, `FlatContract.RosterComparison.fixed_iff` shows that a match is equivalent to all of the following.

* The raw bytes encode a valid witness for that statement.
* The roster in that witness equals the specified members, including each public key, stake and position.
* The proof fits the size limit. After those members come exactly 80 hint bytes per selected position and the remaining body, both returned unchanged.

The proof uses exact encoding and decoding. It requires no assumption that a digest has a unique preimage. The [Rust substitution theorem](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-06) replaces just the admission step with the generated Rust model. Caller and signature checks here still use Lean. Neither a matching roster nor a matching digest authenticates the hints or the rest of a compact proof.

### A caller decision that changes the outcome

Take the three members with stakes 3, 2 and 1. The caller knows a statement with all three bits set. The submitted vote has only the first two signatures. Five of six stake units clear strict quorum. The roster and the files stay identical between the next two trials.

* With a fixed bitmap the caller requires three signers. The combined comparison rejects.
* When the caller accepts a submitted bitmap the two signers suffice. The comparison succeeds and returns the 160 hint bytes. This says nothing about the contents of those hints.

`FlatContract.RosterComparison.bitmap_policy` proves the general rule. Equal bitmaps give exactly the same result, including any returned bytes. Different bitmaps always give rejection under the fixed policy.

The [two-file examples](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/full) include both trials and one actual 1,024-signature vote. On the full vote, all 53,248 member bytes agree and the body contains 310,512 bytes. This exercise requires access to the disclosed batch. The future compact verifier can use only its public inputs, configuration and proof.

# BLAKE3 and signature equations

The application uses standard BLAKE3 with 32-byte results, using its key derivation, keyed hashing and extendable output modes. The Lean model covers the bounded inputs needed here. See the [BLAKE3 specification](https://github.com/BLAKE3-team/BLAKE3-specs/blob/ac784c9f22a48327782f042ec2f4d8126b3b1744/blake3.tex#L200-L468) and the [pinned signature specification](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex).

## What the BLAKE3 proof covers

Start with `Blake3Chunk`. Its only library is Lean’s prelude. Its keyed operation takes a 32-byte key, up to 1,024 input bytes and a counter `t`. It returns the 32 bytes at offset `64t`. The bound `t < 2^58` puts the end of that window below `2^64`. Key derivation uses the standard initial words, mode 32 for the context and mode 64 for the material. Both inputs must fit a single chunk. Both operations reject inputs outside these bounds.

The direct definition consumes 64 bytes at a time while more than 64 remain. It always has a final block, even for empty input. A positive multiple of 64 uses a full final block. The first and last flags can apply to the same block. Every non-final block uses chunk number zero. Only the final compression uses the requested output counter and the root flag.

Compare the calculation in `ApplicationHash`, which indexes a block list and executes two half-steps per mixing operation. `Blake3Agreement.gates` relates the 336 carry words and the wire equations to the direct seven-round calculation for every padded input. `Blake3Agreement.keyed` and `Blake3Agreement.derive` connect both byte algorithms, including little-endian loads, serialization and final-block handling. Both implementations also run against the [published BLAKE3 test vectors](https://github.com/BLAKE3-team/BLAKE3/blob/3d2992d47ca48a023da9f20dd458d1dadc3ab895/test_vectors/test_vectors.json).

`Blake3Application` proves the bounds for each kind of call in the vote, roster, verification and mathematical signing definitions. Its `flat` theorem replaces answers to every requested compression with the direct calculation. The requests and non-hash operations are still shared. Review the transcription against the standard. Agreement alone supplies no cryptographic assumption or proof of the production implementation.

## The vote and the key

The first 76 bytes of the statement are the encoded vote. Derive the vote identity with the identity context below. Then use that 32-byte result as the BLAKE3 key and the complete 48-byte verification key as input. The result is the 32-byte message verified by BLINCS. The roster length, commitment and signer bitmap are public certificate data. They are outside this signed message.

The exact context strings are UTF-8 bytes with no extra terminator. The historical word `epoch` inside these strings is part of the domain separation.

```
crosslink_zkp_epoch 2026-12-18 identity v1
crosslink_zkp_epoch 2026-12-18 roster leaf v1
crosslink_zkp_epoch 2026-12-18 roster node v1
```

## Ordered roster commitment

A leaf contains the public key followed by the same stake widened to eight little-endian bytes. Apply key derivation under the leaf domain to those 56 bytes. Pad the list of leaf digests to the next power of two with all-zero 32-byte digests. A singleton already has its root. Each parent uses the node domain on its left digest followed by its right digest. The maximum depth is ten.

The length is a separate public input. The conditional binding theorem considers only pairs of actual leaf inputs and actual parent inputs in the two trees being compared. Within each domain it assumes that equal digests on those inputs imply equal input bytes. It then proves equality of each ordered key and stake at fixed length and equal root. Bounding the chance that the premise fails remains an explicit security obligation.

## The raw signature

The signature profile is BLINCS, the BLAKE3 instantiation of SLINCS-128 in revision `2026-12-10-r2`. A public key consists of a 32-byte public seed and a 16-byte root. A signature occupies exactly 6,656 bytes. A layer contains 64 chain disclosures followed by the indicated binary authentication path. Each tree node occupies 16 bytes.

```
Bytes             Meaning
[0, 32)           salt
[32, 3104)        16 FORS disclosures with 11 siblings apiece
[3104, 4256)      WOTS-MT and 8 siblings
[4256, 5408)      WOTS-MT and 8 siblings
[5408, 6656)      WOTS-MT and 14 siblings
```

The first message-digest call uses the public seed and the salt to derive a message key. Hash the 32-byte application message under this key. The third call finalises that result with the public seed in a distinct domain. Read the digest as a little-endian integer. Bits `[0, 176)` select 16 FORS indices of 11 bits apiece. Bits `[176, 206)` select the 30-bit hypertree position. The high 50 bits do not enter either selection. Verify the disclosures, fold the 16 roots, complete each layer's chains, fold their endpoints, and follow the binary authentication path. The last node must equal the root in the public key. A tweaked call uses keyed BLAKE3 at byte offset `64t`, where `t` is the encoded counter. It takes the specified 16 or 32 bytes within the first half of that output block.

Honest signing correctness is a separate theorem. For any modeled key material, signing randomness and 32-byte application message, verifying the constructed signature recovers the generated public root. This functional statement neither assumes nor proves unforgeability. Test fixtures use public deterministic material and are unsuitable for validator credentials.

## Which chains do the 89 steps belong to?

Every WOTS-MT layer has 64 chains. Each chain has four steps in total. Its digit is the number the verifier still has to perform, from zero to four. A total of 89 leaves many possible assignments. `WotsPlacement.Matches` checks the assignment from a 16-byte input without running the greedy decoder.

Read the bytes as two little-endian 64-bit words. Number the bits of the combined value from zero, least significant first. At each stage, take the positions of the indicated digit in the remaining list, numbered from zero. The positions must have the stated count. For increasing positions `p₀, p₁, …`, sum `choose(pⱼ, j+1)`. It must equal the unsigned value of that stage’s bit field. Delete those positions, preserving order.

```
Digit   Bit interval   Chains available   Positions selected
0       [0, 57)                  64                    23
1       [57, 92)                 41                    14
2       [92, 116)                27                    12
3       [116, 128)               15                     9
4       remaining                 6                     6
```

An all-zero input gives 23 zeros, 14 ones, 12 twos, 9 threes and 6 fours in that order. Rotating those digits keeps the 89-step total but fails the position check. The second field uses seven bits of the first word and 28 of the second. `WotsAgreement.fields_eq` covers this boundary.

The unique matching list is exactly the verifier’s schedule. All sixteen input bytes can be recovered from the list. Two schedules with one at least as large on every chain must therefore encode the same input, since their sums agree. These are facts about positions and counts. Signature authenticity needs its own argument.

## Why the application counts 561 calls

Verifying the 32-byte message itself takes 560 BLAKE3 compressions. Crosslink first binds the vote identity to the public key, adding one. The counts below cover one supplied signature after the shared vote identity is available.

```
Vote and key binding                          1
Message digest                                3
FORS trees and root folding                  197
Three WOTS-MT layers, 89 + 21 each           330
Binary paths, 8 + 8 + 14                      30
Total per selected position                  561
```

Each disclosed row contains a prescribed block, 336 carry words and the compression answer. A step requests its input block before seeing the answer. Later steps can depend on earlier answers. The wire equations determine both the carries and the response. The plan consumes the entire list. Thus a fixed witness admits exactly one accepting row sequence if and only if it satisfies the application relation.

For a valid witness with `n` members and `k` selected positions, the reference evaluation uses `3 + 2 + n + (2^ceil(log₂ n) − 1) + 561k` requests. The first three cover the vote. The next two prepare the roster contexts. The tree uses one leaf call per real member and one call per internal node. The singleton case with one signer uses 567 calls. A fully selected roster of 1,024 gives 574,464 signature calls and 2,052 additional calls, totalling 576,516.

The production benchmark counts the signature calls in its compression argument. The Lean reference additionally expands the vote and roster computation. It evaluates non-hash operations directly and reads every row. Proving the compact argument enforces these same requirements is a separate, open task.

# The proposed proof contract

This is the M2 design checkpoint. The interface states obligations on a future proof system without selecting one. It does not yet give the transcript or an executable verifier for a compact certificate.

## Generation and completeness

A configuration contains a version, a profile and the complete parameter bytes. The format contract requires at least one enabled configuration. A system supplies size limits and algorithms. For each configuration, statement and witness, `System.generate` is a probability law on optional proof bodies. Encoding a successful body yields bytes. A generation failure retains its probability mass.

For an enabled configuration, fix the completeness error before choosing a witness. On every valid witness the probability of producing no proof or a rejected proof must be at most that error. The error must be less than one. With a zero bound, every supported outcome succeeds. The proof of `Complete.generates` rules out satisfying this contract by always failing.

The internal BLINCS signer constructs one signature. `Materials.witness` assembles the roster and selected signatures. The honest prover interface takes this witness as an input. The compact proof prover still needs a mathematical definition of randomness, witness construction, commitment, transcript, openings, binding to public inputs, proof encoding and every failure path.

## Verification and byte limits

`Accepts` takes the configuration, public statement bytes and proof bytes. Its arguments exclude the private witness. The proposed parser returns a proof body and remaining bytes. A complete accepted proof has no remainder, re-encodes exactly and identifies the same configuration. It needs a valid public header and must pass every check defined by the chosen system.

An unsupported configuration must reject. Every enabled proof limit is positive and at most 1 MiB. A complete format must round-trip every encoded body and account for all bytes on any successful parse. Malformed public data and overlong proofs are in scope. The proposed production contract bounds work and scratch space and requires length rejection before reading either input buffer on enabled configurations.

The next design decision must fix the protocol, parameters, parsing order, transcript events, challenge generation, proof layout, exact verification equations and permitted profiles. The v3 benchmark and its individual lemmas cannot fill those obligations automatically.

# Security claims under review

The classical and quantum goals use the same application, configuration and public verifier. They require separate models of computation, cost bounds and error terms. Each family needs an in-scope program and auxiliary input. Nonemptiness alone cannot establish realistic coverage of an adversary class.

## What a claim has to bound

Computational soundness bounds the probability of accepting a public byte string for which no valid witness exists. The experiment lets the program choose the statement and proof. Statement binding asks a separate question. Can a single proof be accepted against two different statement byte strings in the same configuration, even when both statements happen to be true?

Knowledge soundness asks for a stronger result. Choose one admissible extractor for each in-scope program before choosing its auxiliary input. A joint execution produces a public submission and an optional opening. Bound the work of that execution, the probability of acceptance without a valid returned opening, and the change in the distribution of public outputs. The statistical comparison covers every event in both directions.

The proposed strict goal includes copied certificates. A separate, weaker formulation permits exact previously issued statement and proof pairs in a pre-existing history. Each recorded pair must have an honest valid origin. This exception has no approval. The choice matters to a proof of knowledge for a transferable certificate.

The copy requirement has a quantitative consequence. Fix a program, then use the same extractor for every permitted auxiliary input and every set of accepted submissions. The real probability of landing in that set is at most the probability that the joint execution lands there with a valid opening, plus the extraction and distribution losses. In particular, an in-scope program that always forwards an issued pair obliges that extractor to reproduce the exact pair with an opening with positive probability. The two losses must sum to less than one. The model must justify what information is available and how the extractor works.

The Lean implication from knowledge to computational soundness adds extraction error and public distribution loss. Its hypotheses must still be met. The implication gives no numerical estimate for the production proof system.

## Classical and quantum scope

The cost record separates steps, storage, advice, hash queries, signing queries, proving queries, quantum gates, qubits and coherent hash queries. Classical budgets have zero quantum resources. The quantum proposal permits coherent access to the hash interface. Signing and proving requests exchange classical bytes.

The probability distributions here describe observed classical outputs. They leave concrete semantics for programs, quantum state and auxiliary advice open. Any proof must justify how the extractor uses state, how the budgets bound preprocessing and all invocations, and how an idealised oracle argument relates to standard BLAKE3. A quantum label alone supplies none of these guarantees.

The name BLINCS-128 and the 16-byte node width do not determine a concrete end-to-end soundness level. Signature authenticity, proof-system knowledge and the ensuing authorisation claim each require their own documented assumptions, cost model and error accounting.

## When can one experiment justify another?

Suppose a security result is available for an abstract experiment. Fix the same system, public configuration and adversary model in the experiment we care about. A proof must cover every in-scope program and auxiliary input, preserve the resource conditions and bound the change in the output distribution on every event. Call this last allowance `d`.

For strict knowledge, the translation also needs a way back. For each program, translate a single extractor without knowing the individual auxiliary input. Check its cost. Bound the change in the full joint distribution of submissions and openings on every event by `j`. Looking only at submissions can hide a change in which witness an extractor returns.

The sufficient condition `Simulation.transfer` assigns these allowances separately.

```
Obligation                               Additional allowance
Soundness                                d
Statement binding                        d
Extraction failure                       j
Change in public law due to extraction   d + j
```

Both soundness and binding still need bounds below one. The two knowledge allowances, added to the original knowledge bounds, must sum to less than one. The joint law enters both knowledge calculations. The two uses cover different events.

This result only transfers a proved claim when the simulation hypotheses hold. No such simulation has been supplied. A change of hash function, a change of verifier or a move from classical to quantum computation each needs its own argument. A signing history would need a comparison that also retains that history.

## From returned signatures to authorisation

The external record fixes the expected statement, authoritative members and positions allowed for the vote. The roster must have the expected commitment and meet all admission rules. Every marked position must belong to the allowed set, which accounts for endorsements and the positions treated as compromised. This initial formulation fixes that record for the auxiliary input. Dynamic roster changes and adaptive compromise are outside it.

A bad delivery is a verified submission of the exact expected public bytes for which the external authorisation rule fails. The conditional theorem adds four terms. They cover failure to return an opening, a roster exception, a returned signature outside the allowed set and the change in public distribution. The same extractor must satisfy all bounds simultaneously. An abstract existence proof for some signature would be insufficient.

One example external record associates each signing event with the enrolled key and either the exact 76 vote bytes or an indication of other use. All replicas and repeated uses count towards the signing budget. If compromised keys hold at most a third of all stake and the authorisation rule and lifetime assumptions hold, selected positions outside that set with recorded endorsements hold strictly more than a third of all stake. This statement concerns a trusted record. No verifier can establish its completeness from the certificate alone.

Those four bounds are pending. A successful proof would still leave the caller responsible for the provenance of its authority record, the lifetime signing budget and the chain rules.

## Who supplies the bitmap?

The basic authorisation goal fixes an expected signer bitmap before the submission. A more general deployment may know the vote, roster length and root, and receive the bitmap from the submitter. The full verification input still includes the exact bitmap. Only the time at which the caller learns it changes.

The distinction matters even though each accepted public byte string can have only one matching bitmap. A probability bound proved for each separately fixed bitmap need not hold for a bitmap chosen together with the certificate. The proposed extra premise `FlatContract.BitmapAuthorisation` bounds the joint events for the choice actually submitted. The signing record, identities and compromise set stay fixed. The same extractor has to satisfy all the bounds.

Lean proves that this premise would imply the fixed-record goal. It also gives the conditional endorsement bound directly for submissions with any bitmap and for a conforming implementation. All component bounds remain open. A design that relies on a submitted bitmap needs evidence for this stronger premise.

## What if more signatures are requested before submission?

A fixed record describes a completed history. An experiment that permits further signing requests has to associate each submission with the uses that took place before it. The proposed `SigningLog` starts with the authoritative record and appends each successful use. It keeps the vote, ordered roster and compromised keys fixed. A refused request may consume budget without recording a use. For each recorded use, at least one signing query must be charged.

The additional goal `LoggedAuthorisation` compares the joint distribution of submissions and new events. Consider two outcomes indexed by a public flag. If a signing event occurs only when the flag is set, reversing which flag triggers that event can preserve both individual distributions while changing their association. A comparison on the pair sees the difference. Erasing the added events must recover the original experiment exactly.

The conditional calculation first bounds bad deliveries while lifetime usage remains within the allowance. To remove that condition, establish a hard bound on each key's usage or add the probability of exceeding the allowance. One sufficient policy reserves room for every remaining query on each uncompromised key before the experiment starts. This is conservative. A different policy can prove the same limit directly.

The signing history is part of a proposed security model. No log is sent to the certificate verifier. Faithful logging, event order, the cutoff at submission, complete accounting across replicas and the specific attacker and extractor semantics all require independent justification. The model does not cover changing the roster or compromise set during the experiment.

## Which bytes did a signing key actually sign?

An endorsement record names the 76-byte vote. BLINCS authenticates the 32-byte message derived from that vote and the enrolled key. Signature correctness alone cannot bridge the two. `MessageRecord` and `MessageLog` keep the input bytes of non-vote signatures too. Erasing those bytes must preserve the order and number of uses, with each use charged to the same key as before.

Consider an extracted signature for a selected, uncompromised key on the authoritative roster while the lifetime allowance holds. Suppose the exact vote has no recorded endorsement under that key. Lean proves that the relevant signature exception is the union of four events.

1. No signing action under this key used the target message. This is the case that needs an authenticity argument for a fresh BLINCS input.
2. A different use of the key already signed those exact bytes. A signing policy can exclude this event, for example by dedicating a key to voting.
3. A different vote signed by this key gave the same 32-byte vote identity.
4. A different vote identity gave the same key-bound BLINCS message for this key.

The last two cases concern separate BLAKE3 operations. The statement only compares values from actual histories. It requires no assumption of global injectivity. The events can overlap when there are several signing actions or missing endorsements.

The proposed `MessageAuthorisation` goal requires bounds for all four events under one extractor and the same joint law. Their sum can replace the signature term in the previous calculation. A restriction excluding 32-byte non-vote inputs discharges only the second term and must cover all earlier uses, all replicas and any new signing in the joint run. Every other bound remains open.

## What would an accepted observation mean?

Pick an event that describes what the caller saw. For example, the caller read the expected vote, roster length and root, a particular position was marked, and at least one verifier accepted. The event may further restrict the bitmap, the certificate or the signing history. The history is available to the experiment alone.

`MessageAuthorisation.events` states a conditional bound. It requires the format contract, both verifier correspondence proofs, the detailed authorisation premises, the compromise cap and the lifetime bound on the actual observations in the event. One extractor per program must work for every permitted auxiliary input and every such event.

The real probability of the event is at most the joint probability of that event with a fully accounted opening, plus the extraction, roster, signature and distribution losses. The four signature exceptions enter once. There is no extra factor for the number of signer masks or implementations.

In a fully accounted outcome both verifiers accept the same request. The opening checks as a disclosed batch with the submitted bitmap and the authoritative members. Each selected key outside the compromise set has a recorded vote action in the detailed history. The independent caller check recovers exactly the opening’s statement.

With enough uses reserved on each key, `MessageAuthorisation.frequent` supplies an existence result. If the real probability of the event exceeds the sum of losses, at least one supported joint outcome has those properties. It need not correspond to a particular execution that a caller observed. The bounds, histories and extractor remain open obligations.

## What follows for two separate votes?

Suppose two observations have the same ordered members. Set aside all keys compromised in either observation. Require that their combined stake is at most one third. A separate cap for each observation could cover different keys and would leave the combined stake unspecified.

The two strict quorums overlap in more than one third of the stake. If both observations have the required endorsements, at least one key in the overlap lies outside the combined compromise set. It is marked in both public statements and recorded for the respective votes in both histories.

`MessageOutput.pair_bound` allows correlated observations. Given one law for the pair and valid error bounds on the two individual distributions, the chance of two caller acceptances without any such key is at most the sum of those bounds. Establishing the common roster, combined cap and individual bounds is essential. This compares two flat observations. It supplies no proof merge, conflict rule, attribution to a person or finality decision.

# Implementation and trust boundaries

The independent Lean reference and a portable Rust implementation must each refine the same decision on their entire input domains. The outcome distinguishes a normal Boolean result, a fault and nontermination. Only a Boolean can satisfy the contract. Both acceptance and rejection matter. A successful comparison between two programs cannot by itself prove that the decision is secure.

For the complete verifier, the reference should handle mathematical finite buffers. The initial Rust contract quantifies over lengths up to `2⁶³ − 1`. It assumes readable owned slices, a prevalidated configuration and the platform semantics being modeled. File handling, the operating system and host resource failure require separate treatment. The resource observations must come from real execution semantics. Inventing a cost function would leave that obligation open.

## Do both implementations have the same goals?

Yes, conditional on both correspondence proofs and the bounded format. `FlatContract.Execution.same_goals` gives a precise comparison. Restrict the machine to representable buffers and treat only a returned Boolean true as acceptance. The mathematical acceptance predicate already implies those size bounds. The honest error event, including complete failure to return a proof, therefore has exactly the same probability on each implementation.

The adversarial events also agree. False acceptance means accepting a statement for which no disclosed batch could pass. Rebinding requires the same proof to pass against two different statements. Strict extraction additionally checks the actual returned opening. Encoding that opening as a disclosed batch and checking it must succeed, and its public bytes must exactly match. The existence of an unrelated valid batch cannot substitute for a correct extractor output.

The proof in `FlatContract.ProtocolGoals.implementations` considers one draw from the honest prover. If either verifier fails on those same bytes, the specification has failed as well. The probability of failure by either verifier therefore equals the single specified failure probability. There is no need to add the two probabilities. For every valid witness, some single supported output must be accepted by both implementations. This argument assumes completeness with error strictly below one.

The comparison preserves the original cost, error and distribution bounds. Satisfying either implementation contract still leaves a separate obligation to prove the security of the mathematical protocol under each model.

## What extraction covers

The pilot takes two valid immutable borrowed slices and has no configuration argument. Each modeled length is bounded by `Usize.max`, which is `2⁶⁴ − 1` on the checked 64-bit target. That model bound does not imply a slice of that size can physically exist. The proposed complete verifier uses a smaller limit.

The portable Rust 2024 pilot has no enabled crate features or external crate dependencies. The checked profile is little-endian `x86_64-unknown-linux-gnu` with optimisation level 3, overflow checking enabled and debug assertions disabled. [Charon](https://github.com/AeneasVerif/charon) extracts the pinned program and [Aeneas](https://github.com/AeneasVerif/aeneas) translates it to Lean. Regeneration checks the tool versions, input files, features and target, and compares the generated Lean text. Direct proofs establish termination with the specified result, including index and integer bounds. The joint proof connects this result to the independent Lean decision.

Trust rustc to lower the source to MIR, Charon to produce LLBC, and Aeneas to generate Lean, including the conversion of loops to recursion. The receipt records input and generated model hashes. The correspondence trusts these translations and the specified arithmetic and slice semantics. It makes no claim about a deployed binary, compiler correctness, operating system behaviour, accelerated intrinsics or CPU dispatch. The existing optimized Rust verifier has no end-to-end correspondence theorem. The reference verifier of compact proofs is also still to be implemented.

## Can I run the translated Rust function directly?

The interpreter runs the Aeneas function on a subset of the roster examples. This includes the three-member quorum combinations, all 48 differing key-byte positions, lengths 31, 32 and 33, an out-of-range high bit at length 1,023 and both sides of the 1 MiB proof limit. Sixteen cases requiring long scans of large rosters have no direct interpreter result. The independent Lean code and native Rust reader run on all admission examples.

The input adapter builds a length-indexed list for each slice. `RustPilot.packed_eq` proves equality with the original conversion. `Admission.execute_agrees` proves the adapter and the generated function give a normal result for every representable input, including those omitted from the interpreter tests. The adapter distinguishes an ordinary zero return from failure to obtain a value. Test harness execution, file operations, available stack space and native code generation remain separate assumptions.

The test driver also calls the unmodified Rust translation that returns all three slices. `Admission.executeParts_agrees` covers their contents and the normal rejection case. A direct run checks the two split points and reconstructs the entire input byte for byte. The 1 MiB case is slow in the Lean interpreter because the translated slice operations construct length-indexed lists. The Rust pilot borrows slices without copying the proof. The model relates the byte sequences. Rust reference validity and memory provenance remain separate assumptions.

## How to review a result

Start with the unresolved security and protocol questions. Then inspect the application rule, its signed examples and the exact byte contract. Each review question below has a primary declaration, related Lean declarations, assumptions, limits and an independent human status.

A definition records a proposed meaning. A theorem establishes its conclusion under its stated hypotheses. A conditional result highlights a premise such as a security guarantee that still needs an independent argument. An open goal names what is required. Tests, extracted-model proofs and end-to-end coverage are distinct kinds of evidence.

The declaration browser shows each elaborated type, the defining expression when present, a link to pinned source, direct dependencies and the canonical kernel expression. For structures, inspect the constructor type as well. Pretty printing helps reading. The fingerprint uses the exported expressions and their dependencies.

Use the Trace dependencies link on any review question to inspect its named roots, the other types and definitions which give them meaning and the additional terms used in proofs. Open a declaration to see one path back to the question. Some declarations affect the meaning of one question and only the proof of another. Assumptions and build inputs can also affect a review independently of those links.

Consider the [nonempty signer theorem](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatSpec.Admissible.signers_nonempty). Its type mentions admissibility. The strict quorum inequality appears in the [constructor of that predicate](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatSpec.Admissible.mk). In the [quorum example](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#compare/quorum), selecting four stake units out of six fails the strict test `12 < 12`. Allowing equality would reverse that decision. The printed type of the nonempty signer theorem would stay the same.

The [replay evidence](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#evidence) explains how to test two temporary copies. The first uses a different proof of the same result. The second keeps that proof script and makes quorum inclusive. Both edits affect evidence. Only the change to the predicate affects the meaning of the claim.

A change to a reviewed meaning or its assumptions makes that review stale. A change only to proof tactics can preserve semantic approval while requiring new build evidence. The Rust pilot also binds the exact reviewed source bytes. Even a Rust comment change requires re-review of those source-level claims. Review assignments and dated decisions have a separate history. The history ties each reviewed statement to a release commit, a checked source commit, the register digest and the statement and evidence fingerprints. Reviewers can reproduce these values from the committed snapshot. Verifying who made the decision and whether it was authorised still requires the external record. Successful tests, automatic checks and design approval never grant human audit status.
