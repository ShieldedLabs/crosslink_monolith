module
public import NamedWorkerFlow

@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
open NativePlan PlanCost RustCall
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 1000000

def nameFront (key : Key) (finalizerWords : Nat) (finalizer pkHints : Bytes) : Flow Unit := do
  let msg ← NativePlan.call 0 (8 * finalizerWords)
  fixes msg 4 finalizerWords finalizer
  withKey key do
    let salt ← NativePlan.call (1 <<< 54) 32
    let inner ← NativePlan.call 0 32
    copy4 inner 0 salt
    copy4 inner 4 msg
    let digest ← NativePlan.call (2 <<< 54) 32
    copy4 digest 4 inner
    fixes digest 14 4 pkHints

def specNameFront (id pk hints finalizer : Bytes) (finalizerWords : Nat) : Model Unit := do
  let msg ← Algebra.call id 0 (8 * finalizerWords)
  Algebra.fix msg 4 finalizerWords finalizer
  let salt ← Algebra.call pk (2^54) 32
  let inner ← Algebra.call pk 0 32
  Algebra.copy inner 0 4 salt
  Algebra.copy inner 4 4 msg
  let digest ← Algebra.call pk (2*2^54) 32
  Algebra.copy digest 4 4 inner
  Algebra.fix digest 14 4 hints

theorem named_front_ok {id pk : Bytes} {k key : Key}
    (hk : matchesKey k id) (hp : matchesKey key pk) (hints finalizer : Bytes)
    (n : Nat) (hn : n ≤ 6) :
    Align (nameFront key n finalizer hints) (specNameFront id pk hints finalizer n)
      k key 0 4 (fun _ => True) := by
  unfold nameFront specNameFront
  simp only [Nat.shiftLeft_eq,Nat.one_mul]
  apply NativePlan.seq (call_ok hk (by decide : 0 < 561) 0 (8*n) (by decide) (by omega))
  rintro _ rfl
  apply NativePlan.seq (fixes_ok 0 4 n finalizer (by decide) (by omega))
  intro _ _
  apply switch
  apply NativePlan.seq (call_ok hp (by decide : 1 < 561) (2^54) 32 (by decide) (by decide))
  rintro _ rfl
  apply NativePlan.seq (call_ok hp (by decide : 2 < 561) 0 32 (by decide) (by decide))
  rintro _ rfl
  apply NativePlan.seq (copy4_ok 2 0 1 (by decide) (by decide) (by decide))
  intro _ _
  apply NativePlan.seq (copy4_ok 2 4 0 (by decide) (by decide) (by decide))
  intro _ _
  apply NativePlan.seq (call_ok hp (by decide : 3 < 561) (2*2^54) 32 (by decide) (by decide))
  rintro _ rfl
  apply NativePlan.seq (copy4_ok 3 4 2 (by decide) (by decide) (by decide))
  intro _ _
  exact fixes_ok 3 14 4 hints (by decide) (by decide)

def specNamed (id pk hints finalizer : Bytes) (n : Nat) : Model Unit := do
  specNameFront id pk hints finalizer n
  let packed := low 32 hints
  let ht := packed >>> 176 % 2^30
  let roots ← forIn [:16] [] (PlanCost.fors pk packed ht)
  let node ← Algebra.quad pk roots.reverse (7*2^54+ht*16) 2 2
  let s ← forIn [8,8,14].zipIdx (node,ht) (PlanCost.layer pk hints)
  Algebra.fix s.1 14 2 (pk.drop 32)

theorem specLegacy (id pk hints : Bytes) : specNamed id pk hints pk 6 = Algebra.signature id pk hints := by
  rw [NativePlan.split_signature]
  rfl

def planNamed (pk hints finalizer : Bytes) (n : Nat) : Flow Unit := do
  nameFront (keyOf pk) n finalizer hints
  let packed := low 32 hints
  let ht := packed >>> 176 % 2^30
  let roots ← NativePlan.forest packed ht
  let node ← NativePlan.crown ht roots
  let s ← rises hints node ht
  fixes s.1 14 2 (pk.drop 32)

theorem plan_named_ok (id pk hints finalizer : Bytes) (n : Nat) (hn : n ≤ 6) :
    Align (planNamed pk hints finalizer n) (specNamed id pk hints finalizer n)
      (keyOf id) (keyOf pk) 0 561 (fun _ => True) := by
  have ht := Nat.mod_lt ((low 32 hints) >>> 176) (Nat.two_pow_pos 30)
  simp only [planNamed,specNamed]
  apply NativePlan.seq (named_front_ok (key_ok id) (key_ok pk) hints finalizer n hn)
  intro _ _
  apply NativePlan.seq (roots_ok (key_ok pk) (low 32 hints) _ ht)
  rintro roots ⟨hv,hl⟩
  apply NativePlan.seq (crown_ok (key_ok pk) _ ht roots hv hl)
  intro node hi
  apply NativePlan.seq (rises_ok (key_ok pk) hints node _ hi ht)
  intro s hs
  exact fixes_ok s.1 14 2 (pk.drop 32) hs (by decide)

theorem front_matches (p : RustPaths.Path) (finalizer : Option Key) (valid : WordDigits.Valid p)
    (bs : Bytes) (n : Nat) (words : selectedWords p finalizer = DigestWindow.words n bs) :
    modelFront p finalizer = nameFront (DigestWindow.key p) n bs (WordDigits.recovered p).2 := by
  have len : (DigestWindow.words n bs).length = n := by simp [DigestWindow.words]
  simp only [modelFront,nameFront,words,len,DigestWindow.fill_eq,DigestWindow.digest_eq p valid]

theorem plan_matches (p : RustPaths.Path) (finalizer : Option Key) (valid : WordDigits.Valid p)
    (bs : Bytes) (n : Nat) (words : selectedWords p finalizer = DigestWindow.words n bs) :
    modelSignature p finalizer = planNamed (WordDigits.recovered p).1 (WordDigits.recovered p).2 bs n := by
  simp only [modelSignature,front_matches p finalizer valid bs n words,DigestWindow.key_eq p valid,
    planNamed,DigestWindow.load_ok _ _ (DigestWindow.tree_ok (DigestWindow.path p)),
    DigestWindow.forest_ok,DigestWindow.packed_eq p valid,pure_bind,
    DigestWindow.rises_ok p valid,WordDigits.rises_ok p valid,
    DigestWindow.last_eq p valid,DigestWindow.fill_eq]

theorem named_plan (b : State) (p : RustPaths.Path) (finalizer : Option Key) (valid : WordDigits.Valid p)
    (bs : Bytes) (n : Nat) (words : selectedWords p finalizer = DigestWindow.words n bs) :
    namedRoot eval b (namedProject p finalizer) =
      exec (planNamed (WordDigits.recovered p).1 (WordDigits.recovered p).2 bs n) b checkCount := by
  rw [named_signature,plan_matches p finalizer valid bs n words]


/-- The extracted worker emits the plan from the independent build state.
    The starting evaluation sink may already have nonzero weights. -/
theorem exact_schedule (b : State) (p : RustPaths.Path) (finalizer : Option Key)
    (valid : WordDigits.Valid p) (id bs : Bytes) (n : Nat) (hn : n ≤ 6)
    (words : selectedWords p finalizer = DigestWindow.words n bs)
    (key : b.key = keyOf id) (start : b.next = 0#usize)
    {r e : RustEval.Row → ScalarBridge.E} {xs : Tape}
    (record : Recorded r e xs b.sink) :
    ∃ out : State, ∃ commands,
      namedRoot eval b (namedProject p finalizer) = ok out ∧
      out.next.val = 561 ∧ out.key = keyOf (WordDigits.recovered p).1 ∧
      run b.sink commands = ok out.sink ∧
      Recorded r e (commands.foldl emit xs) out.sink ∧
      (specNamed id (WordDigits.recovered p).1 (WordDigits.recovered p).2 bs n).run
          (planned b.next xs) = ((),planned out.next (commands.foldl emit xs)) := by
  obtain ⟨⟨⟩,t,commands,flow,_,count,finalKey,execCommands,records,build⟩ :=
    plan_named_ok id (WordDigits.recovered p).1 (WordDigits.recovered p).2 bs n hn
      (pass b) key (congrArg UScalar.val start) record
  refine ⟨back t,commands,?_,count,finalKey,execCommands,records,build⟩
  have done : (back t).next = CALLS := by
    apply UScalar.eq_of_val_eq
    change t.next.val = CALLS.val
    rw [count,CALLS]
    rfl
  rw [named_plan b p finalizer valid bs n words,exec,flow,bind_ok,checkCount,
    (massert_ok _).mpr done,bind_ok]

end
end RustSignature
