----------------------------- MODULE Arithmetic -----------------------------
EXTENDS Wide
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1
Exact ==
    LET r == Rows[i]
    IN /\ WideLess(r.a, r.b) = r.less
       /\ WidePlus(r.a, r.b) = r.sum
       /\ WideTimes(r.a, r.b) = r.product
=============================================================================
