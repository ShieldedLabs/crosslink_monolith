<a id="section-15"></a>

## 15. ACCOUNTING AND THE ACCELERATION STRUCTURE

Every party, at every query resolution, must agree exactly on the value produced for each recipient.

<details>
<summary><strong>Rationale</strong>: why an acceleration structure, and why determinism over precision</summary>

Very many unmergeable bonds; finalizers, miners and wallets need fast answers (finalizer weight, what is final, what my bonds are worth). An acceleration structure over bonds is required, and it depends on payout details, so it follows them.

Integer zatoshis divided by an arbitrary total stake guarantee some rounding error. It is minor and should be apportioned sensibly, but the requirement above stands. Determinism beats precision.

</details>

<details>
<summary><strong>Implementation detail</strong>: defer everything</summary>

Bond creation is cheap; ongoing work is per-finalizer and global; an individual bond's value is computed only on query or at unbond.

</details>
