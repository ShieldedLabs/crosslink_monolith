------------------------------ MODULE HotKeyReplay ------------------------------
EXTENDS HotKey, Sequences
CONSTANT Rows
VARIABLE index
Init == index = 1
Next == IF index = Len(Rows) THEN UNCHANGED index ELSE index' = index + 1
ObservedHotKeyContext == ContextAdmission(Rows[index])
=============================================================================
