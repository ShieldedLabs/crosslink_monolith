# Penalty for Failure to Defend

The framework for comparing Crosslink's security quantitatively with pure proof of work and with Tendermint-like BFT protocols is the penalty for failure to defend, written $PFD$.

## Key properties

- A $PFD$ is specific to a security property. $PFD_{liveness}$ and $PFD_{finality}$ differ, so no protocol has a single top-line number.
- $PFD$ is not "cost to attack". The penalty may fall on players other than the attacker, and successful attacks tend to cost less than designers and analysts expected.
- Neither $PFD$ nor cost to attack settles whether an attack is financially feasible, because neither captures what the attacker earns.
- A $PFD$ is either a _gauge_ or a _rate_. In Tendermint protocols it is a gauge: a large bond that can be slashed, a financial value. In proof of work it is a rate: the loss of a future stream of revenue over time.
- A gauge and a rate cannot be compared directly. They have different units, and their trade-offs in compromise, response and recovery are qualitatively different.

TODO: Develop the framework: define $PFD$ for each Crosslink property, and say how a gauge and a rate are brought to a common footing.
