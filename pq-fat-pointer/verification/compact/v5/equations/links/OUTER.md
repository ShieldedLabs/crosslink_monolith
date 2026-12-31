# The flat link verifier entry

[The wrapper](LinksOuter/Checked.lean) relates the actual entry to
[the physical dot-product reader](ROUNDS.md). Given a constructed
instance, its exact signer count and the first-pass transcript frontier,
`RustLinksOuter.checked` supplies all of the following facts.

* The concrete [layout getter](../../RustLayout/Getters.lean) returns the
  selector length for this signer count. Both batches come from successive
  calls to the RustNonce reader. The first batch contains that many
  challenges and the next one contains exactly 18.
* The vector-to-array conversion preserves column order and its length
  check succeeds. The next physical transcript has the original,
  arbitrary suffix. The equality to `RustLinksTape.verify_dot` preserves
  its full result, including errors and returned transcript.
* On each reversed point of the required length, the captured evaluator
  receives those same selectors and columns, the same path vector and
  key, and the checked equality-table function. Its reply, including a
  possible rejection, decodes to the link specification on both modeled
  hosts.

[The source projector](outer_project.py) extracts `Instance` and
`links::verify`. The bare function item fails to translate with the
pinned Aeneas version because of an unsupported higher-ranked lifetime
constraint. The only change to the verifier body is eta expansion of
`crate::checked_eq::eq_table_checked` to
`|ys| crate::checked_eq::eq_table_checked(ys)`. It captures no state.
[The invocation lemma](LinksOuter/Handoff.lean) proves that the generated
call forwards the exact checked function for any evaluation handler.
`wired` specializes that handler extensionally in Lean. The equality
test on functions is a model condition discharged in `call`. No new
runtime test is required. The nominal record conversion keeps every
field. The source projection uses the verified getter for `log`, so it
does not duplicate the layout computation.

[The adapters](LinksOuter/FunsExternal.lean) model the standard Rust
`TryFrom<Vec>` operation by its exact array-length test. Both branches
are specified. The result unwrap uses Aeneas and never consults the
formatting placeholder on this path. This boundary assumes the Rust
library semantics and successful allocation. The translation introduces
a single `Reader` parameter in the generated function module.
`NativeWire.checked` supplies the finite wiring model and its host
assumptions. The remainder of `verify_dot`, machine code and hardware
are outside this proof.

Put the checked outputs for `LinksTape.Delayed`, `RustLayout.Getters`,
`NativeWire.Checked` and their dependencies on `LEAN_PATH`.
Use the pinned tools and the stock kernel with a new destination.

```sh
bash check_outer.sh /absolute/path/to/pq-fat-pointer /new/outer-output
```

The script verifies the input hashes and projection anchors, regenerates
the Charon and Aeneas output, compares both Lean modules, audits local
declarations, then runs the direct and fresh kernel checks.
