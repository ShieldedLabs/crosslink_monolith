module
public import GkrTape.Physical

/-! Locate both layers, the gate operands, memory samples, limbs, beta
    and the entire ordered slice vector in the same first-pass tape. -/
@[expose] public section
namespace RustGkrTape
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Round Point)
open Compact.Portable Compact.Portable.NativeInitial
set_option maxHeartbeats 2100000
set_option maxRecDepth 2800

structure Data where
  gates : List Round
  x : Scalar
  y : Scalar
  z : Scalar
  memory : Point
  low : Scalar
  high : Scalar
  beta : Scalar
  words : List Round
  slices : Point
  gate_count : gates.length = 14
  memory_count : memory.length = 4
  word_count : words.length = 8
  slice_count : slices.length = 64

def Data.words_log (q : Data) : List Event :=
  q.words.flatMap WhirTape.encode ++ q.slices.map Event.value

def Data.after_gate (q : Data) : List Event :=
  q.memory.map Event.challenge ++
    (.value q.low :: .value q.high :: .challenge q.beta :: q.words_log)

def Data.events (q : Data) : List Event :=
  q.gates.flatMap WhirTape.encode ++ (.value q.x :: .value q.y :: .value q.z :: q.after_gate)

def packing (g : Shape) : Walk Unit := do
  draw 64
  FlatProtocol.rounds g.highLog 2
  readScalars 64
  draw (g.logCalls + 18)
  FlatProtocol.rounds g.logCalls 2
  readScalars 32
  draw 5
  readScalars g.groups
  draw 17

theorem packing_segment {roots : WhirFlow.Roots} (g : Shape) : Segment roots (packing g) := by
  unfold packing
  refine (NativeInitial.draws 64).follow ?_
  refine (NativeInitial.rounds g.highLog 2).follow ?_
  refine (NativeInitial.values 64).follow ?_
  refine (NativeInitial.draws (g.logCalls + 18)).follow ?_
  refine (NativeInitial.rounds g.logCalls 2).follow ?_
  refine (NativeInitial.values 32).follow ?_
  refine (NativeInitial.draws 5).follow ?_
  refine (NativeInitial.values g.groups).follow ?_
  exact NativeInitial.draws 17

def pieces : Walk Unit := do
  FlatProtocol.rounds 14 2
  readScalars 3
  draw 4
  readScalars 2
  draw 1
  FlatProtocol.rounds 8 2
  readScalars 64

theorem pieces_segment {roots : WhirFlow.Roots} : Segment roots pieces := by
  unfold pieces
  refine (NativeInitial.rounds 14 2).follow ?_
  refine (NativeInitial.values 3).follow ?_
  refine (NativeInitial.draws 4).follow ?_
  refine (NativeInitial.values 2).follow ?_
  refine (NativeInitial.draws 1).follow ?_
  refine (NativeInitial.rounds 8 2).follow ?_
  exact NativeInitial.values 64

theorem explode {c d : Cursor} (h : pieces.run c = some ((),d)) :
    ∃ q : Data, WhirTape.Delta c d q.events := by
  unfold pieces at h
  obtain ⟨_,_,a,h⟩ := WhirTape.steps h
  obtain ⟨_,m₀,b,h⟩ := WhirTape.steps h
  obtain ⟨_,m,e,h⟩ := WhirTape.steps h
  obtain ⟨_,r₀,f,h⟩ := WhirTape.steps h
  obtain ⟨_,r,i,h⟩ := WhirTape.steps h
  obtain ⟨_,_,j,k⟩ := WhirTape.steps h
  obtain ⟨gates,hg,gate⟩ := WhirTape.rounds_two a
  obtain ⟨vs,hv,values⟩ := WhirTape.values b
  have fields : ∃ x y z, vs = [x,y,z] := ⟨_,_,_,List.eq_getElem_of_length_eq_three vs hv⟩
  obtain ⟨x,y,z,rfl⟩ := fields
  rw [TapeOod.draw_run] at e i
  have md := (Prod.mk.inj (Option.some.inj e)).2
  have rd := (Prod.mk.inj (Option.some.inj i)).2
  subst m
  subst r
  obtain ⟨memory,hm,mem⟩ := WhirTape.draws 4 m₀
  obtain ⟨ls,hl,limbs⟩ := WhirTape.values f
  obtain ⟨lo,hi,rfl⟩ := List.length_eq_two.mp hl
  obtain ⟨betas,hb,challenge⟩ := WhirTape.draws 1 r₀
  obtain ⟨beta,rfl⟩ := List.length_eq_one_iff.mp hb
  obtain ⟨words,hw,word⟩ := WhirTape.rounds_two j
  obtain ⟨slices,hs,slice⟩ := WhirTape.values k
  refine ⟨⟨gates,x,y,z,memory,lo,hi,beta,words,slices,hg,hm,hw,hs⟩,?_⟩
  exact gate.then_ (values.then_ (mem.then_ (limbs.then_ (challenge.then_ (word.then_ slice)))))

structure Cut (g : Shape) (c last d : Cursor) (rest : List Event) (q : Data)
    (tail : List Event) : Prop where
  split : rest = q.events ++ tail
  reached : ∀ roots, WhirFlow.Flow roots c q.events d
  clear : d.ground = none
  run : (packing g).run d = some ((),last)
  next : ∀ roots, WhirFlow.Flow roots d tail last

variable {g : Shape} {start c last : Cursor} {raw : Bytes} {rest all pre : List Event}

theorem prepared {t : ReaderNonce.T} (h : RustStackTape.Cut g start last c all pre rest)
    (live : Live raw t c) :
    ∃ q d tail, Cut g c last d rest q tail ∧ Pending raw d t q.events := by
  have run := h.run
  rw [show RustStackTape.later g = (pieces >>= fun _ => packing g) by
    simp only [RustStackTape.later,pieces,packing,bind_assoc]] at run
  obtain ⟨_,d,initial,body⟩ := WhirTape.steps run
  obtain ⟨q,order⟩ := explode initial
  have first := fun roots => pieces_segment (roots := roots) _ _ h.clear initial
  have read := fun roots => (first roots).emit order
  have clean := (first (fun _ => [])).2
  have post := fun roots => packing_segment (roots := roots) g _ _ clean body
  obtain ⟨⟨tail,flow⟩,_⟩ := post (fun _ => [])
  have eq := List.append_cancel_left ((h.next (fun _ => [])).events.symm.trans (order.then_ flow.events))
  exact ⟨q,d,tail,⟨eq,read,clean,body,fun roots => (post roots).emit flow.events⟩,c,live,read⟩

end RustGkrTape
