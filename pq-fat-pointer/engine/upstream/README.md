# Local WHIR backend

These crates provide the field arithmetic, transcript, WHIR, allocation
and parallel execution used by the Crosslink engine. Cargo builds them
from this repository.

The retained code originated at [leanVM revision 029b584](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16)
and incorporates Crosslink's BLAKE3 transcript and commitment changes.
See [LICENSE-APACHE](LICENSE-APACHE) and [LICENSE-MIT](LICENSE-MIT).
