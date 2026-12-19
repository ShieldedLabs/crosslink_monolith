# Measurements

Single runs on a Linux KVM guest exposing 16 vCPUs on an Intel Core
i7-13700HX. Peak RSS was measured with GNU time. The host had more than
8 GiB available. Proving times include witness generation, sequential
child proofs and their verification after program initialization. Verify
times are separate verifier runs with the program initialized. The release
build uses the local CPU and leanVM log inverse rate 1.

| BLINCS-128 votes | Prove | Cold prove | Root bytes | Verify | Peak RSS |
|---|---:|---:|---:|---:|---:|
| 1 | 10.42 s | 10.87 s | 335,752 | 18.12 ms | 2.84 GiB |
| 2 | 22.15 s | 22.59 s | 314,544 | 18.42 ms | 2.85 GiB |

One vote used five compression proofs of 1,926,734 VM steps each and
a 1,492,970-step recursive signature proof. The pair added a 642,263-step
merge. A 1,024-signature batch passed native validation. A full BLAKE3
proof at that size has not been timed. The five-second target is unmet.

The same machine ran upstream leanVM 029b584 with
`cargo leanvm-bench aggregate --xmss 1300 --log-inv-rate 2 --repeat 1`
in 2.12 s (1,105,620 VM steps, 252.5 KiB, 15.065 ms verification,
5.182 GiB peak). This uses the native Keccak instruction and a different
signature and public statement.
