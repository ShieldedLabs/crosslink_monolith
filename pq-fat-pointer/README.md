# Crosslink fat pointers

A certificate proof shows that finalizers with more than two thirds of a roster's stake signed each
certificate in a list. The caller supplies the votes and rosters from its own chain.

`zebrad` makes and checks these proofs in processes of its own, as
[`zebrad certificate-proofs`](../zebra-crosslink/zebrad/src/certificate_proofs.rs), over a
[framed stdin/stdout interface](../zebra-crosslink/zebra-state/src/new_network/proof_program.rs).

- [`recursion-vm`](recursion-vm/README.md): one proof for a chain of certificates.
- [`recursion-blake3`](recursion-blake3/README.md): the proof of a certificate's BLAKE3 hashes.
- [`upstream-vm`](upstream-vm/README.md): the leanVM crates that both build on.
- `certificate-list`: the list of certificates a proof is checked against.
- `statement`: what is proven of one certificate, and the prover's input.
- `blincs`: BLINCS signature verification, with a plain reference signer for tests.
