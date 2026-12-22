module
import all TapeBufferReader
public import PhysicalRoute

/-!
Concrete transcript backend for the translated v5 verifier driver.
It starts at the domain and input digests and returns the complete ordered
events or ordinary rejection. Equation checking stays in Lean.
-/
@[expose] public section
namespace Compact.Portable.PhysicalKernel
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract TapeBuffer PhysicalTape
set_option maxHeartbeats 650000

/-- Give the translated front reader the smaller of the declared budget
    and the actual machine slice. Short inputs are processed normally. -/
def divide (n : Nat) (p : Slice U8) : Result (Slice U8 × Slice U8) := do
  let k := min n p.val.length
  let pair ← RustRoster.tape_front p (machine k ((Nat.min_le_right ..).trans p.property))
  match pair with
  | some parts => ok parts
  | none => fail .panic

theorem divide_exact (n : Nat) (p : Slice U8) :
    divide n p ⦃ pair =>
      bytes pair.1 = (bytes p).take n ∧ bytes pair.2 = (bytes p).drop n ⦄ := by
  unfold divide
  apply spec_bind (TapeCursor.front p _)
  intro out h
  change out.map TapeCursor.pairBytes = TapeCursor.cutFront (bytes p) (min n p.val.length) at h
  rw [TapeCursor.cutFront,ite_eq_left (by rw [bytes_length]; exact Nat.min_le_right ..)] at h
  rcases out with _ | ⟨a,b⟩
  · contradiction
  simp only [Option.map_some,TapeCursor.pairBytes,Option.some.injEq,Prod.mk.injEq] at h
  rw [spec_ok,h.1,h.2]
  by_cases full : n ≤ p.val.length
  · rw [Nat.min_eq_left full]
    exact ⟨rfl,rfl⟩
  · have le : (bytes p).length ≤ n := by rw [bytes_length]; omega
    rw [Nat.min_eq_right (by omega),← bytes_length,List.take_length,List.drop_length,
      List.take_of_length_le le,List.drop_eq_nil_of_le le]
    exact ⟨rfl,rfl⟩

theorem domain_size : (Hash.domain marker).length = 32 := by
  simp [Hash.domain,Hash.hash,Blake3Chunk.write]

def startup (g : Shape) (seed : Root) (p : Slice U8) : Result State := do
  let z ← TapeSponge.xof "FS/init" (by simp [TapeSponge.label]; decide +kernel)
    (Hash.domain marker ++ rootBytes seed) (by simp [domain_size,rootBytes])
  let b ← RustRoster.tape_buffer z.1
  let (front,back) ← divide (frontBytes g) p
  ok ⟨⟨front,b,[]⟩,back,none⟩

theorem initialize_exact (g : Shape) (seed : Root) (p : Slice U8) :
    startup g seed p ⦃ t =>
      let chain := Hash.hash "FS/init" (Hash.domain marker ++ rootBytes seed)
      ∃ s, Represents t.reader.buffer s ∧ t.ground = none ∧
        view t s = TapeOod.initial g chain (bytes p) ⦄ := by
  unfold startup
  apply spec_bind (TapeSponge.init_hash _ _ domain_size (by simp [rootBytes]))
  intro z hz
  apply spec_bind (reset _)
  intro b rep
  apply spec_bind (divide_exact _ _)
  rintro ⟨a,d⟩ ⟨ha,hd⟩
  apply (spec_ok _).mpr
  refine ⟨_,rep,rfl,?_⟩
  change bytes a = _ at ha
  change bytes d = _ at hd
  simp only [view,TapeOod.initial,ha,hd,hz.1]

def finish (x : Option (Unit × State)) : Option (List Event) := do
  let (_,t) ← x
  guard ((bytes t.reader.tail).isEmpty && (bytes t.back).isEmpty && t.ground.isNone)
  return t.reader.events.reverse

private theorem finish_exact (out : Option (Unit × State)) (expected : Option (Unit × Cursor))
    (h : Related out expected) : finish out = TapeOod.finish expected := by
  rcases out with _ | ⟨_,t⟩
  · change expected = none at h
    rw [h]
    rfl
  obtain ⟨s,_,eq⟩ := h
  simp [eq,finish,TapeOod.finish,view]

def replay (k : Nat) (seed : Root) (p : Slice U8) : Result (Option (List Event)) := do
  if 1 ≤ k ∧ k ≤ 1024 then
    let start ← startup (shape k) seed p
    let out ← execute (PhysicalRoute.route (shape k)) start
    ok (finish out)
  else ok none

theorem replay_exact (k : Nat) (seed : Root) (p : Slice U8) :
    replay k seed p ⦃ out => out = readFrom k (rootBytes seed) (bytes p) ⦄ := by
  unfold replay
  split
  · rename_i valid
    obtain ⟨lo,hi,lanes⟩ := TapeOod.shape_bounds k valid.1 valid.2
    apply spec_bind (initialize_exact _ _ _)
    rintro t ⟨s,rep,clear,start⟩
    apply spec_bind (PhysicalRoute.route_exact _ hi t s rep clear)
    intro out h
    rw [spec_ok,finish_exact _ _ h,start]
    simp [readFrom,FlatProtocol.replay,TapeOod.finish,TapeOod.initial,guard,valid,lo,hi,lanes]
  · rename_i invalid
    simp [readFrom,FlatProtocol.replay,guard,invalid]

def kernel : RustRoster.Kernel Unit (List Event) where
  read n seed p := replay n.val seed p
  equations := leanKernel.equations

theorem kernel_eq : kernel = leanKernel := by
  unfold kernel leanKernel
  congr 1
  funext n seed p
  obtain ⟨out,eq,h⟩ := TapeBufferReader.found (replay_exact n.val seed p)
  rw [h] at eq
  exact eq

theorem kernel_laws : Laws kernel (fun _ => Eq) := kernel_eq.symm ▸ lean_laws

theorem kernel_agreement (c : Config) (r : Request) : run kernel c r = reference c r :=
  agreement kernel_laws c r

theorem kernel_refines : Refines candidate slice64 (run kernel) :=
  portable_refines kernel_laws _

end Compact.Portable.PhysicalKernel
