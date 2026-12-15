------------------------------ MODULE Directed ------------------------------
(*
    Small schedules for the simulated transport. The controller applies inputs
    before serving the indicated second. Silence means STP reports no outcome.
    Full blocks command admission. Pause stops both consumers. Neither changes
    the clock. The two overdue cases are deliberate negative controls.
*)
EXTENDS SeedDeadline, TLC

Cases == {
    <<"Silent", "base", "ok", <<<<2 * MaxGap + 1, "End">>>>>>,
    <<"QueueBoundary", "base", "ok",
        <<<<0, "Full">>, <<MaxGap, "Free">>, <<MaxGap + 1, "End">>>>>>,
    <<"QueueOverdue", "base", "late",
        <<<<0, "Full">>, <<MaxGap + 1, "Free">>, <<MaxGap + 2, "End">>>>>>,
    <<"RetryBoundary", "shared", "ok",
        <<<<1, "Full">>, <<MaxGap, "Free">>, <<MaxGap + 2, "End">>>>>>,
    <<"DelayedConsumer", "base", "ok",
        <<<<0, "Pause">>, <<MaxGap, "Resume">>, <<MaxGap + 1, "End">>>>>>,
    <<"HungConsumer", "shared", "late",
        <<<<1, "Pause">>, <<MaxGap + 1, "End">>>>>>,
    <<"CallbackTwice", "shared", "ok",
        <<<<1, "Callback">>, <<100, "Lost">>, <<102, "Failed">>,
          <<110, "Callback">>, <<211, "End">>>>>>,
    <<"CallbackWhileQueued", "base", "ok",
        <<<<0, "Full">>, <<9, "Callback">>, <<10, "Free">>, <<110, "End">>>>>>
}

VARIABLE scenario
Init == /\ scenario \in Cases
        /\ PrintT(<<MaxGap, scenario>>)
Next == UNCHANGED scenario
=============================================================================
