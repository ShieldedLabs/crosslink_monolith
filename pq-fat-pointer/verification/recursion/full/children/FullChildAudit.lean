import FullBound
import FullSwitch
import FullNeighbours
import QuorumEntry
import ReaderBytes
import FullUpperBinding

#print axioms NamedRoster.Recursion.Capacity.bound
#print axioms NamedRoster.Recursion.Capacity.tape_budget
#print axioms NamedRoster.Recursion.Capacity.cap
#print axioms Compact.Full.Quorum.step_gates
#print axioms Compact.Full.Quorum.checks_exact
#print axioms RustFullQuorum.borrow_loop
#print axioms RustFullQuorum.add_steps
#print axioms RustFullQuorum.rows_checked
#print axioms RustFullQuorum.verifies
#print axioms Compact.Full.Switch.field_gate
#print axioms Compact.Full.Switch.restore
#print axioms Compact.Full.Switch.route_apply
#print axioms Compact.Full.Switch.retained
#print axioms Compact.Full.Neighbours.step_agrees
#print axioms Compact.Full.Neighbours.compare_high_first
#print axioms Compact.Full.Neighbours.shared_parent
#print axioms Compact.Full.Neighbours.repeated_leaf

#print axioms NamedRoster.Recursion.Transcript.frame
#print axioms NamedRoster.Recursion.Transcript.digest_agrees
#print axioms NamedRoster.Recursion.Transcript.squeeze_agrees
#print axioms NamedRoster.Recursion.Transcript.cached_once
#print axioms NamedRoster.Recursion.Transcript.grind_agrees
#print axioms RustFullReader.step_key_bytes
#print axioms RustFullReader.loopFrame
#print axioms RustFullReader.squeeze_exact
#print axioms RustFullReader.squeezeBytes
#print axioms RustFullReader.squeeze_xof
#print axioms Compact.Full.Upper.no_alias
#print axioms Compact.Full.Upper.child_bands
#print axioms Compact.Full.Upper.bind_upper
