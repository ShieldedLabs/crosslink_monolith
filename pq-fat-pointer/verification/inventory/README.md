# Lean declaration inventory

**Flat proofs only. Recursion is excluded from verification claims.** The inventory
still records historical and recursive modules to account for every local declaration.
Inclusion is neither human approval nor a claim about an implementation.

## Reproduce

Run the following with Bash in `pq-fat-pointer/formal` for a local preview.
Use the official build and replay for review evidence. Write output outside
the repository. The intermediate stream contains proof terms and can be large.

```bash
set -euo pipefail
lake build
mapfile -t modules < <(python3 -c 'import tomllib; print(*tomllib.load(open("lakefile.toml", "rb"))["defaultTargets"], sep="\n")')
LEAN_ABORT_ON_PANIC=1 lake env lean -t0 --run DeclarationExport.lean "${modules[@]}" |
  python3 ../verification/inventory/index.py --lakefile lakefile.toml > /tmp/blincs-inventory.json
python3 -B ../verification/inventory/test_inventory.py
python3 -B ../verification/inventory/test_semantics.py
```

For the Rust extraction project, run the exporter under its own Lean environment.
Pass the full set of local module names, including nested names such as `Pilot.Read`,
to Lean and pass the same list to `index.py --modules ...`. Reserve `--lakefile`
for the formal project with one module per library. When combining inventories,
check duplicate module records for agreement and preserve both toolchain manifests.

## What is checked

The exporter loads trusted Lean build products at the private import level.
Like the Lean frontend it enables module initializers. Only run it on trusted
builds. Its single process retains the imported environment until exit. It reads
the kernel constants of the requested modules, including private helpers,
instances, inductives, constructors, recursors and compiler-generated names.
The index rejects a missing trailer, unexpected module counts, duplicate
rows, unresolved local references and ambiguous dependency names. The combined
environment uses the standard Lean printer for `do` expressions. This avoids
the Aeneas `casesOn` printer indexing partially applied generated recursors.
It has no effect on the digested kernel terms.

Lean may generate the same equation or simplifier congruence lemma independently
in several importing modules. The exporter checks the parent with Lean's equation
API or its congruence extension, requires no user source range and compares the
complete theorem records including private proof expressions by structural equality.
All other repeated names fail, even for identical user-written theorems. A shared
helper has one row with the first module in lexical order under `module`, remaining
origins under `alsoIn`, and its defining constant under `equationFor` or
`congruenceFor`. Follow that constant for the source location. Count the row for
every origin to reproduce per-module audit counts. Keep it once for dependency
graphs and counts of distinct declarations. The trailer checks all occurrences
against each module's raw constant count.

Each record includes the module, fully qualified name, declaration kind, private
and safety flags, a readable type, and the definition body when applicable.
`line` and `endLine` follow Lean's one-based declaration ranges, which can include
documentation or be absent for generated terms. `typeDeps`, `valueDeps` and
`proofDeps` are direct references. For inductives, `valueDeps` includes constructors
and the mutual family. Cycles are expected. `external` maps foreign references to
their owning modules. `axioms` is Lean's transitive set including proofs. A release
must separately check the allowlist and rerun kernel replay. The exporter records
evidence even for fixtures with extra axioms so reviewers can see them.

## Rechecking a claim

* `sha256` commits to the local declaration, including universe arguments, type,
  definition body and constructor or recursor data. For a theorem it excludes
  the proof term. `proofSha256` separately identifies that term.
* For human review, follow `typeDeps` and `valueDeps` to a fixed point with a
  visited set. Include the resulting names, local fingerprints, axiom sets,
  pinned external dependencies and declared assumptions. Include dependencies
  used only in proofs in the build evidence. If such a proof adds an assumption,
  the transitive axiom set changes.
* Source positions and pretty printing are for navigation. The display may
  abbreviate implicit arguments and proof subterms. Pass `--include-terms` to
  retain the exact input to each statement digest under `kernel`. This option
  does not change fingerprints.

`kernel` is the array `[name, kind, universeCount, unsafe, partial, type, body]`.
Name components are strings or numeric suffixes. An expression is `[root, nodes]`
where children point to earlier entries in the node array. The encoder uses
de Bruijn indices for bound variables and universe parameter positions for
levels. It removes source metadata and binder spelling, preserves binder kinds
and literal values, and shares identical subterms. Types and definition bodies
use the same representation. Inductives, constructors and recursors instead
have structured body records in [DeclarationExport.lean](../../formal/DeclarationExport.lean).
The digest uses compact UTF-8 JSON of `["blincs-lean-v1","statement",kernel]`.
Proof terms use the tag `proof`. This is a fingerprint of elaborated syntax.
Equivalent rewrites that elaborate differently can trigger review.

## Testing review invalidation

[`test_semantics.py`](test_semantics.py) compiles a small Lean module in a fresh
temporary directory for each edit. It runs the exporter and the [review
register](../register/core.py) on the resulting declarations. The synthetic
fixture intentionally omits external version pins from the fingerprint
context. Published review packets include those pins.

The theorem under review says that an approved selection has no more stake
than the total. Its type stays identical in every test. The approval predicate
is inductive, so finding its premises requires following the constructor.

| Single edit | Expected review outcome |
| --- | --- |
| Accept exactly two thirds of stake by changing `>` to `≥` | Stale |
| Change the inferred stake-weight instance | Stale |
| Change the limit in a constructor premise | Stale |
| Rewrite only the proof while keeping the same axioms | Same meaning, new proof and evidence fingerprints |
| Introduce `Classical.choice` in a proof helper | Stale, even with the same root proof term |
