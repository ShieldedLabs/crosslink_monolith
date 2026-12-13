<a id="part-vi"></a>

# PART VI — OPEN QUESTIONS

<details>
<summary><strong>Other details</strong>: open questions</summary>

### Header and encoding

- Which storage option from section 3 to adopt; survey actual version-field use on chain; talk to miners, pools and exchanges.
- Fixed-size fat pointer via a zero-knowledge proof over the signatures: feasibility and proving cost.
- Exact encoding of the fat pointer and certificate, including the "do not include by" field.

### Protocol details

- Timeout/abandonment rule for "not yet determinable" (section 5).
- Whether BFT genesis points at PoW genesis or `h1` (section 8).
- Confirm the one-period bootstrap gaps versus ~100,000 for mainnet (section 8).
- How the active roster is selected (section 11).
- Other anti-tail-thrashing mechanisms (section 1).
- 10% denominator: active-roster stake or total (section 14).
- Lockbox accrual from the 10%: per total or per active (section 14).
- Acceleration structure design (section 15).
- Non-liveness misbehaviour slashing should cover (section 16).
- Certificates produced between slash-config creation and application (section 16).
- Why the parameters are what they are: `σ` = 4, 50/50, 90/10, weekly cadence, two-staking-day window, power-of-ten sizes.

### Networking

- Interleaving the two sync streams in serializable order.
- Bootstrap/peer discovery (DNS?).

### Slash forks

- Recognising peers on another fork as well-behaved (section 16).
- Signed finalizer messaging channel (section 11).

### Signature cryptography

- Aggregate signatures (BLS or similar) to make the signature set fixed-size. Most such schemes assume equal-weight signers; weight by repeated voting scales badly. Weight-aware schemes may exist or be emerging. Parliament-style quantization is an alternative with its own centralization risk.
- Post-quantum story for the fat pointer, bond keys and finalizer keys — not yet considered. Possible collaboration with the post-quantum cryptography team.

### Wallet UX dependent on cryptography

- Automating the withdraw step without a live wallet.
- Scheduling a staking action from a non-staking day without relying on OS wake-up.

### Loose ends

- Andrew had one further point at the end of session 5 that slipped his mind.
- Off-topic musing from the rewards notes: pay miners by block fullness rather than tx fees?

</details>
