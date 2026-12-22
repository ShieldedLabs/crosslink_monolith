module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
import all TapeSchedule
public import PhysicalChecks

/-!
All rounds share one physical state. Each grind is followed by at least
one sampled challenge, even on the final level. Failed checks stop the
program, including short input and failed nonce or Merkle checks.
-/
@[expose] public section
namespace Compact.Portable.PhysicalRoute
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol TapeBuffer PhysicalTape
set_option maxHeartbeats 900000

private def Clears {α} (q : Walk α) : Prop :=
  ∀ c a d, q.run c = some (a,d) → d.ground = none

private theorem into {α β} {f : Walk α} {g : α → Walk β}
    (h : ∀ x, Clears (g x)) : Clears (f >>= g) := by
  intro c a d run
  cases eq : f.run c with
  | none => simp [eq] at run
  | some p =>
    obtain ⟨x,u⟩ := p
    apply h x u a d
    simpa [eq] using run

private theorem outOf {α β} {f : Walk α} {g : α → Walk β}
    (h : Clears f) (k : ∀ x, TapeSchedule.Progress 0 (g x)) : Clears (f >>= g) := by
  intro c a d run
  cases eq : f.run c with
  | none => simp [eq] at run
  | some p =>
    obtain ⟨x,u⟩ := p
    simp [eq] at run
    exact (k x u a d run).2.2 (h _ _ _ eq)

/-- The first iteration clears the cache. Every later iteration preserves it. -/
private theorem loop_clear {α β : Type} {i : α} {xs : List α} {init : β}
    {f : α → β → Walk (ForInStep β)}
    (one : Clears (f i init)) (rest : ∀ a b, TapeSchedule.Progress 0 (f a b)) :
    Clears (forIn (i::xs) init f) := by
  rw [List.forIn_cons]
  refine outOf one ?_
  rintro (_ | x)
  · exact TapeSchedule.unchanged _
  · exact TapeSchedule.zero_loop rest

private theorem clear_challenge : Clears challenge := by
  intro c a d run
  simp [challenge] at run
  obtain ⟨_,rfl⟩ := run
  rfl

private theorem clear_positions (v : FlatProtocol.Level) (pos : 0 < v.count) :
    Clears (positions v) := by
  by_cases h : 0 < v.depth ∧ v.depth ≤ 64
  · have batch : 1 ≤ 192 / v.depth := (Nat.le_div_iff_mul_le h.1).mpr (by omega)
    let n := (v.count + 192/v.depth - 1)/(192/v.depth)
    have nonempty : 1 ≤ n := (Nat.le_div_iff_mul_le batch).mpr (by omega)
    unfold positions
    simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size,
      Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one]
    rw [show (v.count + 192/v.depth - 1)/(192/v.depth) = (n-1)+1 by omega,
      List.range'_succ]
    refine into (fun _ => outOf (loop_clear ?_ ?_) (fun _ => TapeSchedule.unchanged _))
    · exact outOf clear_challenge (fun _ =>
        TapeSchedule.zero_bind (TapeSchedule.zero_loop (fun _ _ => TapeSchedule.unchanged _))
          (fun _ => TapeSchedule.unchanged _))
    · intro i xs
      exact TapeSchedule.zero_bind TapeSchedule.zero_challenge (fun _ =>
        TapeSchedule.zero_bind (TapeSchedule.zero_loop (fun _ _ => TapeSchedule.unchanged _))
          (fun _ => TapeSchedule.unchanged _))
  · intro c a d run
    simp [positions,guard,h,PhysicalTape.failed] at run

private theorem after {α β : Type} {p : Program α} {q : Walk α}
    {f : α → Program β} {g : α → Walk β}
    (a : Clean p q) (b : ∀ x, Sim (f x) (g x)) : Clean (p >>= f) (q >>= g) := by
  intro t s rep clear
  rw [PhysicalTape.bind_run]
  apply spec_bind (a t s rep clear)
  rintro (_ | ⟨x,u⟩) h
  · change q.run (view t s) = none at h
    simp [Related,h]
  obtain ⟨z,ready,eq⟩ := h
  simp only [StateT.run_bind,eq]
  exact b x u z ready

def query (v : FlatProtocol.Level) : Program (List Nat) := do
  PhysicalChecks.nonce
  PhysicalChecks.positions v

def choose (v : FlatProtocol.Level) : Walk (List Nat) := do
  grind
  positions v

theorem query_exact (v : FlatProtocol.Level) : Clean (query v) (choose v) :=
  after PhysicalChecks.nonce_exact (fun _ => PhysicalChecks.positions_exact v)

theorem query_clears (v : FlatProtocol.Level) (pos : 0 < v.count) :
    KeepsClean (choose v) := by
  intro c a d eq _
  exact into (f := grind) (g := fun _ => positions v) (fun _ => clear_positions v pos) c a d eq


/-- Query batches use at least one draw at every specified WHIR level. -/
theorem positive_queries (g : Shape) (bound : g.mu ≤ 30) :
    ∀ v ∈ levels g, 0 < v.count := by
  have h : ∀ n : Fin 31, ∀ k ∈ queries n.val, 0 < k := by decide +kernel
  intro v hv
  rcases List.mem_map.mp hv with ⟨⟨k,i⟩,hm,rfl⟩
  apply h ⟨g.mu,by omega⟩ k
  simpa only [List.zipIdx_map_fst] using List.mem_map_of_mem (f := Prod.fst) hm

def mainBody (g : Shape) : Program Unit := do
  draws (1+g.logCalls)
  PhysicalTape.rounds g.logCalls 3
  PhysicalTape.rounds 14 2
  nextValues 3
  draws 4
  nextValues 2
  draws 1
  PhysicalTape.rounds 8 2
  nextValues 64
  draws 64
  PhysicalTape.rounds g.highLog 2
  nextValues 64
  draws (g.logCalls + 18)
  PhysicalTape.rounds g.logCalls 2
  nextValues 32
  draws 5
  nextValues g.groups
  draws 17

theorem body_exact (g : Shape) : Clean (mainBody g) (TapeSchedule.body g) := by
  unfold mainBody TapeSchedule.body
  repeat first
    | exact (draws_exact _).clean
    | refine conditional (draws_exact _).clean (keeps (TapeSchedule.draw_step _)) (fun _ => ?_)
    | refine conditional (values_exact _) (keeps (TapeSchedule.scalars_step _)) (fun _ => ?_)
    | refine conditional (rounds_exact _ _) (keeps (TapeSchedule.rounds_step _ _)) (fun _ => ?_)

def post (v : FlatProtocol.Level) (root : Bytes) : Program Unit := do
  let qs ← query v
  draws 1
  PhysicalChecks.openRows v root (v.folds == 6) qs

theorem post_exact (v : FlatProtocol.Level) (root : Bytes) :
    Clean (post v root) (TapeSchedule.post v root) := by
  unfold post TapeSchedule.post query
  simp only [bind_assoc]
  exact after PhysicalChecks.nonce_exact (fun _ => both (PhysicalChecks.positions_exact v)
    (fun qs => both (draws_exact 1) (fun _ => PhysicalChecks.rows_exact _ _ _ _)))


def phases : List FlatProtocol.Level → Bytes → Program Unit
  | [],_ => pure ()
  | v::vs,root => do
    PhysicalTape.rounds v.folds 2
    if v.final then
      nextValues (2^v.remaining)
      let qs ← query v
      PhysicalChecks.openRows v root false qs
      PhysicalTape.rounds v.remaining 2
      phases vs root
    else
      let next ← block v.remaining
      post v root
      phases vs next

theorem phases_exact (vs : List FlatProtocol.Level) (root : Bytes)
    (bounds : ∀ v ∈ vs, v.remaining ≤ 30 ∧ 0 < v.count) :
    Clean (phases vs root) (TapeSchedule.levelsWalk TapeOod.opening vs root) := by
  induction vs generalizing root with
  | nil =>
    simp only [phases,TapeSchedule.levelsWalk,List.forIn_nil,pure_bind]
    exact (constant ()).clean
  | cons v vs ih =>
    obtain ⟨bound,pos⟩ := bounds v (by simp)
    have tail : ∀ w ∈ vs, w.remaining ≤ 30 ∧ 0 < w.count :=
      fun w hw => bounds w (by simp [hw])
    rw [phases,TapeSchedule.levels_cons]
    refine conditional (rounds_exact _ _) (keeps (TapeSchedule.rounds_step _ _)) ?_
    intro _
    split
    · refine conditional (values_exact _) (keeps (TapeSchedule.scalars_step _)) ?_
      intro _
      rw [← bind_assoc grind (fun _ => positions v)]
      refine conditional (query_exact v) (query_clears v pos) ?_
      intro qs
      exact conditional (PhysicalChecks.rows_exact _ _ _ _).clean
        (keeps (TapeSchedule.zero_rows _ _ _ _)) (fun _ =>
          conditional (rounds_exact _ _) (keeps (TapeSchedule.rounds_step _ _)) (fun _ =>
            ih root tail))
    · refine conditional (block_exact _ bound) (keeps (TapeSchedule.opening_step _)) ?_
      intro next
      exact conditional (post_exact _ _) (keeps (TapeSchedule.post_step _ _)) (fun _ => ih next tail)

def route (g : Shape) : Program Unit := do
  let root ← block g.mu
  mainBody g
  phases (levels g) root

theorem route_exact (g : Shape) (bound : g.mu ≤ 30) : Clean (route g) (schedule g) := by
  have levelsBound : ∀ v ∈ levels g, v.remaining ≤ 30 ∧ 0 < v.count := by
    intro v hv
    refine ⟨?_,positive_queries _ bound v hv⟩
    rcases List.mem_map.mp hv with ⟨⟨k,i⟩,_,rfl⟩
    exact Nat.le_trans (Nat.sub_le _ _) bound
  rw [← TapeSchedule.route_reference g]
  unfold route TapeSchedule.route
  exact conditional (block_exact _ bound) (keeps (TapeSchedule.opening_step _)) (fun root =>
    conditional (body_exact g) (keeps (TapeSchedule.body_step _)) (fun _ =>
      phases_exact _ root levelsBound))

end Compact.Portable.PhysicalRoute
