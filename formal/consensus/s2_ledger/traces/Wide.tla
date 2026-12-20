-------------------------------- MODULE Wide --------------------------------
EXTENDS Naturals, Sequences

\* TLC's built-in integer products can overflow on real amounts. Amounts
\* have five base-10,000 limbs, least significant first. Products have ten.
\* Each column has at most five products and carry, below 500,000,000.
Radix == 10000
WideZero == <<0, 0, 0, 0, 0>>
WideOne == <<1, 0, 0, 0, 0>>
WideTen == <<10, 0, 0, 0, 0>>
WideLess(a, b) ==
    \E i \in DOMAIN a : a[i] < b[i] /\ \A j \in (i+1)..Len(a) : a[j] = b[j]

RECURSIVE Carry(_, _)
Carry(columns, carry) ==
    IF Len(columns) = 0
    THEN IF carry = 0 THEN <<>> ELSE <<carry>>
    ELSE LET next == Head(columns) + carry
         IN <<next % Radix>> \o Carry(Tail(columns), next \div Radix)

WidePlus(a, b) == Carry([i \in DOMAIN a |-> a[i] + b[i]], 0)

RECURSIVE Column(_, _, _, _)
Column(a, b, k, i) ==
    IF i = 0 THEN 0
    ELSE LET product == IF i <= k /\ k < i + Len(b) THEN a[i] * b[k + 1 - i] ELSE 0
         IN product + Column(a, b, k, i - 1)

WideTimes(a, b) == Carry([k \in 1..(Len(a) + Len(b)) |-> Column(a, b, k, Len(a))], 0)
=============================================================================
