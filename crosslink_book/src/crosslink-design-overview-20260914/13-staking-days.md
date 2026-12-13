<a id="section-13"></a>

## 13. STAKING DAYS

One 24-hour window every three days is a staking day. Bond creation, unbond and withdraw are quantized to staking days.

The slash window (section 16) is also measured in staking days.

<details>
<summary><strong>Rationale</strong>: why staking days</summary>

- Privacy: batching activity into one window every three days removes timing information that could link actions to users.
- Security: unbond and withdraw must land on successive staking days.

</details>
