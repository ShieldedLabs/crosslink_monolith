module
import all NamedPathInput
public import NamedPrefix

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP RustPilot
open HistoricalProtocol FlatSpec

abbrev Invocation (reduce : RustExit.Reduce) :=
  Tape.Invocation (NativeSolverEntry.ops (ReleaseSuffix.pass reduce))

theorem invocation {r : RustExit.Reduce} {ctx : RustInstance.Instance} {tail : Slice U8}
    (call : Invocation r ctx tail) :
    Instance.Matches ctx (bytes call.raw) (bytes call.rows) (bytes call.hints) ∧
      ctx.paths.val.length = call.count.val ∧ Compact.Portable.Standard.rootBytes ctx.seed = Compact.Portable.Standard.rootBytes call.seed ∧
      1 ≤ ctx.paths.val.length ∧ ctx.paths.val.length ≤ 1024 := by
  have decoded := Instance.decoded call.raw
  have original : Instance.decode call.raw = ok (some call.statement) := call.decoded
  rw [original,spec_ok] at decoded
  have built := Instance.admitted call.raw call.rows call.hints tail call.statement decoded.2 call.admitted
  have exactBuilt : Instance.construct call.statement call.rows call.hints = ok (some ctx) := call.built
  rw [exactBuilt,spec_ok] at built
  obtain ⟨v,same,formed⟩ := built
  cases Option.some.inj same
  obtain ⟨valid,_,hintLen,_⟩ := Read.parts_layout call.admitted
  have ⟨_,_,_,_,_,seatBound,_,_,_,quorum,_,_⟩ := valid
  have marked : ctx.paths.val.length = Pilot.count (bytes call.raw) (Pilot.u16 (bytes call.raw) 76) := by
    have eq := congrArg List.length formed.paths
    simpa only [Compact.Portable.PathVector.view,List.length_map,Compact.Portable.PathReader.model,
      List.length_zipIdx,PathInput.markedSeats,PathInput.mark_count] using eq
  have count : ctx.paths.val.length = call.count.val := by rw [marked,call.counted,hintLen]; omega
  have positive := PathInput.positive_count quorum
  have cap : Pilot.count (bytes call.raw) (Pilot.u16 (bytes call.raw) 76) ≤ Pilot.u16 (bytes call.raw) 76 := by
    rw [← PathInput.mark_count]
    exact (List.length_filter_le ..).trans (by simp)
  have roots := Option.some.inj (formed.seed.symm.trans call.seeded)
  exact ⟨formed,count,roots,by omega,by omega⟩

end NamedRoster.Reduction
