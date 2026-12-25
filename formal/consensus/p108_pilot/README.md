# Local P-108 pilot

Review [spec.rs](spec.rs) for voting choices and reaction order,
[effects.rs](effects.rs) for durable authorization of signing and publication, and
[validation_effects.rs](validation_effects.rs) for validation and decision callbacks.
These candidate specifications require human fidelity review.
[REFINEMENT.md](REFINEMENT.md) maps them to TLA+ and Rust and records coverage,
assumptions and open obligations.

## Run

Use Rust supporting edition 2024 and the repository's locked dependencies. The replay now
requires Java and `tlc` on `PATH`; no live network or production keys are used.
Cargo dependencies must already be available for an offline run.

```sh
cargo test --locked --manifest-path tenderlink/Cargo.toml --lib refinement_pilot -- --nocapture
cargo test --locked --manifest-path tenderlink/Cargo.toml --lib signer_error_requires_recovery
cargo test --offline --manifest-path tenderlink/Cargo.toml --test p108_runtime_replay
cargo test --offline --manifest-path tenderlink/Cargo.toml --lib engine::runtime::p108_pass_replay
cargo test --offline --locked --manifest-path tenderlink/Cargo.toml --lib public_retirement
python3 -B formal/consensus/p108_pilot/check_models.py
python3 -B formal/consensus/p108_pilot/check_replay.py
python3 -B -m unittest discover -s formal/consensus/p108_pilot -p 'test_*.py'
```

The fixed trace replay compares signing observations in order against the backend's
decoded replacements, signer calls and results, and complete vote identities at the
engine sink. It matches choice records to approval, signing and decision callback
effects. Capture bytes agree with tracing on, off, repeated and unable to open.
The fixture stops at the engine effect boundary.

To replay the controlled signer test, capture its production signing probes, read the
independent completed-signature count printed by the test, then supply that count:

```sh
SIGNING_TRACE=/tmp/p108-signing.trace cargo test --locked \
  --manifest-path tenderlink/Cargo.toml --lib signer_error_requires_recovery \
  -- --exact engine::tests::signer_errors::signer_error_requires_recovery_before_more_votes --nocapture
python3 -B formal/consensus/p108_pilot/check_signer_trace.py \
  /tmp/p108-signing.trace --expected-signatures 105
```

Use a fresh trace path: production trace writers append. Runtime integration tests require
localhost sockets. The candidate needs fidelity review before it can become authoritative.
