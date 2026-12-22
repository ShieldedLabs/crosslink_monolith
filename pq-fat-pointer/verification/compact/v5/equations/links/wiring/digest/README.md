# Digest windows and native path words

Run `bash check.sh PQ_ROOT NEW_OUTPUT` with WordDigits.Native on LEAN_PATH.
The projection selects the two exact digest computations from the flat
builder. It retains Rust's checked arithmetic and indexing, 64- and 128-bit
shifts, masks, widening and narrowing. A small record projects out the
four-word digest field. The extraction runs on the projected expressions,
not the entire Builder.signature body.

DigestWindow.tree_ok proves the 30-bit tree address at offset 176 for
every four-word digest. DigestWindow.leaf_ok proves all sixteen 11-bit
leaf selectors, including windows crossing a 64-bit boundary. The
packed_eq theorem connects this native memory layout to the independent
little-endian hint bytes on every admitted path.

DigestWindow.signature starts from a native Path. It takes both the
initial public key and final two words from p.pk, all four fixed digest
words from p.digest and each message from p.messages. It runs both
extracted digest selectors, the WOTS decoder and existing checked inner
operations. The resulting schedule agrees with WordDigits.script on
every admitted path. DigestWindow.checked composes that result with the
typed link callback, comparing both success and rejection via
NativeWire.decode. It has no input schedule or decoder hypothesis.

The fixed-word iteration and slicing are modeled in Lean. Other uncovered
boundaries include the outer builder and Rayon controllers, construction
of numeric address words, host platform assumptions and cryptographic
security. No hardening or performance conclusion follows from these proofs.
