# Typed TFC validity during snapshot recovery

P-121 checks one missing-snapshot schedule at the typed proposal boundary.
The scene pins one height, one side-branch snapshot and three linked header
tails. Parent certificate, version, namespace and slash-schedule checks are
premises of this slice.

The independent expected outcomes are intrinsic refusal even with no snapshot,
deferral for missing snapshot context, and acceptance or contextual refusal after
the snapshot becomes known. `Validation.tla` enumerates eight combinations of
those three facts and checks the corresponding verdict and missing-block result.
This finite truth table validates the abstract rule. The Rust comparison comes
from the separate node capture.

`ValidationOrder.tla` adds supplied parent-context availability to the abstract
rule, giving sixteen combinations. Intrinsic invalidity always requires a final
refusal. An intrinsically valid tail with unavailable parent context defers, and
the known-parent subset reduces to the existing snapshot rule. A context-first
abstract evaluator is a negative control. These checks take parent status as an
input. The runtime captures continue to use valid parent context.

`check.py` joins six ordered Objective probe rows to the candidate manifest and
the harness's completed CHECK_POS outcomes. It verifies exact candidate and
snapshot identities, unchanged chain views across each validation, and exact
NeedsBlock identity. The harness records an accepted by-hash snapshot delivery
between the third and fourth verdicts. Its passing completion record and the
feedback completion marker are both required. Missing or misleading observations
and incorrect abstract verdicts are negative controls.

```sh
python3 -B formal/consensus/tfc_validation/check.py --models
BFT_FEEDBACK_NODE=p121 python3 -B formal/consensus/tfc_validation/check.py --node
python3 -B formal/consensus/tfc_validation/check.py --replay FEEDBACK --log LOG --timing TIMING
```

The model's `request` field means a NeedsBlock outcome. A by-hash reply proves
the snapshot was actually requested and received in this schedule. The isolated raw-host
fixture separately observes the missing-block request map. Trailing bytes,
truncation and a canonically encoded intrinsic failure run before the first
valid request, so deduplication cannot hide a spurious enqueue in that phase.
The same canonical bytes agree with typed validation before and after snapshot
arrival. This host fixture supplies checked ledger and proof-of-work premises. The fixture disables full proof of
work and uses intrinsic target checks and contextual time checks. Full canonical-encoding
coverage, other TFC validity rules, parent certificate ordering, certified
network decision ingress and general liveness remain open.

The embedded Trailing Finality draft says that a TFC that fails a rule on its
own bytes is invalid without waiting for chain data. The typed validator checks
tail length, header linkage and each header's own work before the
parent-certificate check can defer. The P-121 fixtures hold parent-certificate
validity fixed and exercise the separate snapshot boundary. Runtime
correspondence for parent-certificate deferral and the ordering of the other
rules remains separate.

The node fixture also passed with recording disabled and with a recorder path
that fails to open. The candidate identities, all selected harness outcomes,
rejection reasons and by-hash delivery agreed across those three runs.
This comparison covers the fixed typed-validation input script.
