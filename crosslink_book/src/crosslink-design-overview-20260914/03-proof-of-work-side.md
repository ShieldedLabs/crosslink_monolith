<a id="part-ii"></a>

# PART II — THE TWO CHAINS

<a id="section-3"></a>

## 3. THE PROOF-OF-WORK SIDE: THE FAT POINTER AND WHERE IT LIVES

### What the fat pointer is

The PoW chain carries, per block, a "fat pointer" to the BFT chain:

- a hash identifying a BFT certificate, and
- a set of Ed25519 signatures attesting to that certificate.

The certificate is referenced by hash rather than embedded by value.

All ledger state — balances, bonds, rosters — lives on the PoW chain. The BFT chain finalizes and holds no state of its own. Every payout, burn or slash is computed from what the PoW chain can observe about the BFT chain, and the fat pointer is the only window.

<details>
<summary><strong>Rationale</strong>: why a hash, and why the signatures sit beside it</summary>

A certificate contains PoW headers, so embedding it in a PoW block would be recursive. Referring by hash breaks the recursion at the cost of the "not yet known" state discussed in section 5.

The fat pointer exists because a certificate cannot carry its own signatures: the signatures are over the certificate, so they cannot be inside it. Several places for the signatures were considered; alongside the hash on the PoW side is the one settled on.

</details>

<details>
<summary><strong>Other details</strong>: fixed-size signature set</summary>

Whether the signature set could be made fixed-size with a different scheme is an open question (Part VI).

</details>

### Where in the PoW block it lives

Which storage option to adopt is not yet settled (Part VI).

<details>
<summary><strong>Implementation detail</strong>: the current approach</summary>

The current implementation modifies the block header directly and bumps the header version. (The version number is [TBC]; "version 5" was dictated but may be a confusion with transaction v5.)

</details>

<details>
<summary><strong>Other details</strong>: consultation with ZIP editors</summary>

A ZIP call on 2025-08-05 with Jack "str4d" Grigg and Daira-Emma established that this is possible but "fractally difficult", and that the options below should be weighed first. Jack has offered to review early designs.

</details>

<details>
<summary><strong>Rationale</strong>: why changing the header is hard</summary>

- ASIC miners may have hardcoded header interpretation. Breaking most miners would structurally reduce PoW security.
- The version field has been used inconsistently in the wild (e.g. big-endian 4 and other small numbers). If mining follows the Stratum protocol of ZIP 301, a strict version == 4 is already required and a plain bump would work; if not, the little-endian signed value must still be positive, so the top bit is available as a flag (the approach ZIP 202 uses for "overwintered"). [TODO: survey actual version-field use on chain.]
- Exchanges and others may have custom parsers. SPV and lightwallet protocols are little used, and the mining-pool population is small enough to talk to individually, which may make this tractable.

</details>

<details>
<summary><strong>Implementation detail</strong>: storage options, in increasing order of change required</summary>

- **a. Commit only.** Do not store Crosslink data; add it to the tree behind the existing 32-byte commitment field whose meaning is versioned. Probably insufficient, since some data must actually be stored.
- **b. Coinbase sigscript.** ~100 bytes, and the cap is far easier to raise than the header. Fits a 32-byte hash of the certificate but not signatures. Compatible with designs that ignore signatures on the PoW side, at the cost that a new PoW block's link cannot be verified as carrying the required votes without consulting an up-to-date PoS service.
- **c. Typed memo bundle on the coinbase transaction (all-zero key), committed to.** Up to 16 KB — ample for the current signature format, perhaps not for anything post-quantum.
- **d. Modify the header directly (current approach).** Daira-Emma's caution: unless notarization proofs are short and constant length they do not belong in the header, and putting them in the coinbase merges the indirection with one that is needed anyway to validate the block. A variable-length vector of 32-byte fields, length fixed by semantic version, is one shape.
- **e. Two-level header:** a small fixed-size header committing to a variable-length non-transaction "sidecar" section that holds the Crosslink data and other things. Jack and Daira-Emma were both in favour if the pain of a breaking header change is being paid anyway; there is a backlog of things they would like to fix at the same time (promoting data currently back-doored through the commitment tree, etc.). Top-level headers should fit in a network MTU; if PoW is not in the fixed part, P2P may need care.

A caveat for any option that keeps the data outside the header: PoS blocks cannot then use the PoW headers they carry to directly reach back-references to earlier PoS blocks.

</details>

<details>
<summary><strong>Other details</strong>: further reading</summary>

ZIP 200 (network upgrade mechanism); zcash issues #172, #5755, #1040.

</details>
