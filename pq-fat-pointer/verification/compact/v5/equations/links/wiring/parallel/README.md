# Parallel link callback

Build with `bash check.sh NEW_OUTPUT` and DigestWindow.Native on LEAN_PATH.

LinkParallel.checked proves that each admitted context and correctly
sized challenge has exactly one result across all modeled schedules.
It is the sequential DigestWindow result and decodes to the independent
PathLink table. The theorem covers both supported host models. total
proves that every individual job terminates normally at this boundary.
A rejected signature returns an application error, not a modeled panic.

Reduced describes the fault-free behavior required from Rayon:

* The input is the original enumerated path slice. Every scheduled
  worker keeps its original index and immutable inputs.
* A successful schedule partitions these jobs without omitting or
  duplicating them. Partitions may be empty, have arbitrary sizes,
  run in any order and join in any binary tree.
* Empty partitions return the zero bias and 18 zero weights. Each
  successful join adds the two biases and corresponding weights.
  init and joined use the extracted Rust zero and F192 additions.
  The standard array constructor must visit the corresponding index
  for every output position.
* An error must originate from an actual worker. Pending work may be
  cancelled, including entire subtrees on either side of a join.
  An observed error cannot produce a successful join. All duplicate
  errors share the same tag in this model. No theorem identifies the
  failing job, payload text or cancellation order.
* The runtime, library and allocator preserve memory and values. No
  worker, scheduler or system failure occurs. Liveness and thread
  safety of the Rayon implementation are outside this proof.

The Rust iterator controller is modeled through these conditions.
The equivalence does not assume a particular tree, number of threads,
ordering, absence of duplicates in value, or successful worker admission.
The model inherits the separate source and CPU boundaries documented
in DigestWindow, WordDigits, NativeWire and their dependencies.
