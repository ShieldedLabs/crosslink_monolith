module

public import CompactReference
public import CompactRoot

@[expose] public section
namespace Compact.Portable
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract

/-- Every reachable call has these properties by the extracted admission proof.
    There is no hypothesis that a hint, transcript or algebra check succeeds. -/
structure Input where
  st : Slice U8
  rows : Slice U8
  hints : Slice U8
  tail : Slice U8
  s : Statement
  r : Roster s
  statement : bytes st = s.encode
  roster : bytes rows = rosterBytes r
  admissible : Admissible s r
  count : (bytes hints).length = 80 * s.signers.card
  size : (bytes rows ++ bytes hints ++ bytes tail).length + 12 ≤ cap

def Input.events (i : Input) :=
  readEvents i.s.encode (rosterBytes i.r) (bytes i.hints) (bytes i.tail)

end Compact.Portable
