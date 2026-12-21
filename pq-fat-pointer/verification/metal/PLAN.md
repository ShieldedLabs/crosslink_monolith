# Metal verification work queue

Keep the [seven human review bookmarks](README.md#audit-queue) open. Resume at M7-01. Every entry below needs independent evidence. Coordinate changes on `dev` before modifying an Apple test supplied by a teammate.

1. Capture and replay dispatches. Include source and fixture digests, function and argument order, buffer views, thread geometry, fences, completion and CPU fallback. Use public synthetic inputs for shared traces.
2. Differentially exercise all nine kernels against CPU or Lean references. Pin seeds, cover size boundaries, offsets and tails, save the smallest reproducible discrepancy and replay it on both implementations.
3. Model host command scheduling, synchronization, memory visibility and failures deterministically on Linux. Exercise different schedules with the same trace and preserve counterexamples. Share the model with deterministic simulation tests where practical.
4. On Apple hardware enable validation, record the actual device and dispatch completions, test each kernel and compare a complete proof with CPU output on identical inputs. Verify both outputs. A missing device, skipped launch or CPU fallback gives no hardware coverage.
5. Extend the Lean shader model and Charon/Aeneas host proofs. Connect launch arguments, index bounds, memory ownership, initialization and completion to the byte computations. Rebuild with the official kernel and replay affected proofs independently of Leap.
6. Track source versions, evidence and assumptions per kernel. A CPU comparison, simulation, hardware test or conditional theorem each answers a different question. No standing CI or paid capacity is required.
