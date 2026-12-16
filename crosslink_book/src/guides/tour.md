# A Visual Tour of Zcash Crosslink

## Zcash PoW

Zcash uses a Bitcoin-like proof-of-work consensus mechanism, which gives partition-tolerant high availability at the cost of forks and rollbacks. The diagram shows proof-of-work blocks pointing to their parents (by the `prevhash` header field). Two objectively verifiable histories lead back from blocks _B₃_ and _B₂'_, and _B₃_ is the longer:

```mermaid
graph TD
    B3([B₃]):::pow --> B2([B₂]):::pow
    B2 --> B1([B₁]):::pow
    B1 --> B0([B₀]):::pow

    %% A split history:
    B2b([B₂']):::powAlt --> B1b([B₁']):::powAlt
    B1b --> B0

    %% Styles defined in mermaid-common-styles.js and mermaid-styles.md
    %% Define PoW block style with dark blue border and oval shape
    classDef pow fill:#fff,stroke:#01579b,stroke-width:3px,color:#000
    %% Define alternative PoW block style with orange fill for caution
    classDef powAlt fill:#ffcc80,stroke:#01579b,stroke-width:3px,color:#000
```
