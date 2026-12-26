# Full two-child recursion

The experimental parent proves complete verification of two ordered flat
v5 certificates. Each child must satisfy its own strict stake quorum.
The recipient supplies the two 238-byte public statements, their expected
configuration and one parent certificate. A relay uses the child proofs
as private inputs. The parent accepts flat children.

The [parent relation](../../compact/v5/FULL.md) specifies the ordered claim.
The [implementation](../../../engine/src/flat/full/) checks both children,
constructs the private witness and verifies the parent opening. See the
[review queue](REVIEW.md) for modeled constraints and outstanding native
correspondence and soundness obligations.

## Reproduce

Run [the v5 fixture generator](../../compact/v5/cases/native.sh) first.
From this directory, pass its output to the parent checks:

```bash
bash check.sh /absolute/new-output /absolute/v5-fixtures
```

The check generates parents, verifies them in separate processes using only
the public inputs, and checks [their expected digests](parents.sha256).
It also tests rejection with reversed statements.

For a standalone run, build from `pq-fat-pointer/engine` and supply
statements from trusted context:

```bash
cargo build --locked --release --example full_pair
exe=target/release/examples/full_pair
"$exe" prove A.public B.public A.v5 B.v5 parent.full
"$exe" verify A.public B.public parent.full
```

The [benchmark driver](bench.py) and [profile-guided build script](profile-pair.sh)
document their arguments and check the pinned proof bytes. See the
[Apple acceleration checks](../../../engine/SME.md#full-recursive-parent)
for dispatch and fallback tests.
