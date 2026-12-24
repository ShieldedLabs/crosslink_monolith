# Bounded defensive recovery obligations

`RecoverySafety.tla` is a **synthetic abstraction**, not a recovery procedure or approval to reuse a signing key. For a previously used key it checks these separate obligations:

- Image admission requires the expected scope and valid slots, and an image no older than a **trusted retained** committed high-water mark. A self-consistent stale backup is insufficient (P-065); losing that trusted signing history closes admission altogether (P-067). Which external evidence, if any, could safely authorize a later recovery is deliberately undecided.
- Signature output requires an admitted image, no total record loss and no established irreversible conflict. A conflicting BFT branch has a durable stop surviving restart (B4). The model assumes the conflict was established; it does not decide the rollback-versus-stop policy or derive the conflict from real chain data.
- Reporting a final marker requires equality with the committed marker (L2). This does not establish durability of a real storage backend.

`latest`, `stale`, `wrong-scope`, `bad-slots` and `missing` are invented images; scope and slot predicates stand for validations that must be checked against real serialized fields. The generation `2` is a finite illustrative ordering, not a protocol limit, height or storage format. Slot bytes, vote signatures, arithmetic boundaries, rollback mechanics and the production admission path are **not verified** by this abstraction; do not use it to authorize live signing or to claim P-069/070/072/073/075 closed. Existing `formal/consensus/signing` checks handle selected signing traces, but do not solve stale backups or total loss.

With TLC on `PATH`, run `python3 -B formal/consensus/recovery_safety/check.py` from the repository root. The normal bound must pass, and eight injected unsafe admission/signing/stop/marker transitions must violate their named invariants. No network, secrets or real keys are used.
