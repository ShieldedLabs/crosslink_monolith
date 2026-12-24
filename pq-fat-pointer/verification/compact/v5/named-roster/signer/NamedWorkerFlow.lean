module
public import NamedWorker

@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 1000000

def namedProject (p : RustPaths.Path) (finalizer : Option Key) : NamedPath :=
  ⟨p.pk, finalizer, p.digest, p.messages⟩

def nameWords (p : NamedPath) : Slice U64 :=
  match p.finalizer with
  | none => Std.Array.to_slice p.pk
  | some finalizer => Std.Array.to_slice finalizer

def readName (p : NamedPath) : Result (Slice U64) :=
    match p.finalizer with
    | none =>
      core.array.Array.index (core.ops.index.IndexSlice
        (core.slice.index.SliceIndexRangeFullSlice U64)) p.pk ()
    | some finalizer =>
      core.array.Array.index (core.ops.index.IndexSlice
        (core.slice.index.SliceIndexRangeFullSlice U64)) finalizer ()

theorem read_name (p : NamedPath) : readName p = ok (nameWords p) := by
  unfold readName nameWords
  split <;> rfl

def namedFront {A : Type} (b : State) (p : NamedPath)
    (k : State → PK → Key → Messages → Result A) : Result A := do
  let words ← readName p
  let len ← 8#usize * words.len
  let (msg,s) ← Builder.call eval b 0#u64 len
  let s ← Builder.named_loop eval s words msg 0#usize
  prefixBody s msg p.pk p.digest p.messages k

theorem split_named (b : State) (p : NamedPath) :
    Builder.named eval b p = namedFront b p after := by
  simp only [Builder.named,namedFront,readName,prefixBody,sliceKey,after,DigestWindow.tree,
    rest,heights,finish,Std.bind_assoc,lift,bind_ok]
  rfl

def selectedWords (p : RustPaths.Path) (finalizer : Option Key) : List Nat :=
  match finalizer with
  | none => PathWords.limbs p.pk
  | some finalizer => PathWords.limbs finalizer

theorem name_contents (p : RustPaths.Path) (finalizer : Option Key) :
    (nameWords (namedProject p finalizer)).val.map (fun x => x.val) = selectedWords p finalizer := by
  cases finalizer <;> simp [nameWords,namedProject,selectedWords,PathWords.limbs]

theorem len_name (p : RustPaths.Path) (finalizer : Option Key) :
    (selectedWords p finalizer).length = (nameWords (namedProject p finalizer)).len.val := by
  simp only [← name_contents p finalizer, List.length_map]
  scalar_tac

theorem name_length (p : RustPaths.Path) (finalizer : Option Key) :
    (selectedWords p finalizer).length ≤ 6 := by
  cases finalizer <;> simp [selectedWords,PathWords.limbs]

theorem readSlice (a : Slice U64) (j : Idx) (h : j.val < a.val.length) :
    Std.Slice.index_usize a j = ok (NativePlan.word ((a.val.map (fun x => x.val))[j.val]?.getD 0)) := by
  obtain ⟨v,hv,eq⟩ := RustYmm.of_spec (Std.Slice.index_usize_spec a j h)
  rw [hv,eq,List.getElem?_map,List.getElem?_eq_getElem h,Option.map_some,Option.getD_some,word_val]

theorem namedLoop {A : Type} (b : State) (a : Slice U64) (msg j : Idx) (m : Nat)
    (len : a.val.length ≤ 6) (h : j.val + m = a.val.length) (k : State → Result A) :
    exec (fillRest msg 4 (a.val.map (fun x => x.val)) j.val m) b (fun _ t => k t) =
      (do let t ← Builder.named_loop eval b a msg j
          k t) := by
  induction m generalizing b j with
  | zero =>
    have ge : ¬j < a.len := by change ¬j.val < a.val.length; omega
    rw [Builder.named_loop,ite_eq_right ge,empty,bind_ok]
  | succ m ih =>
    have lt : j < a.len := by change j.val < a.val.length; omega
    have bound : j.val < a.val.length := by omega
    have next := NativePlan.idx_eq (j.val+1) (by omega)
    rw [Builder.named_loop,ite_eq_left lt,plus_idx _ _ (by scalar_tac),bind_ok,
      readSlice _ _ bound,bind_ok,split,Std.bind_assoc]
    congr 1
    funext t
    rw [plus_idx _ _ (by scalar_tac),bind_ok]
    have eq : (NativePlan.idx (j.val+(1#usize:Idx).val)).val = j.val+1 := next
    rw [←eq,ih {b with sink := t} _ (by omega)]

def modelFront (p : RustPaths.Path) (finalizer : Option Key) : NativePlan.Flow Unit := do
  let words := selectedWords p finalizer
  let msg ← NativePlan.call 0 (8*words.length)
  DigestWindow.fill msg 4 words
  NativePlan.withKey (DigestWindow.key p) do
    let salt ← NativePlan.call (1 <<< 54) 32
    let inner ← NativePlan.call 0 32
    NativePlan.copy4 inner 0 salt
    NativePlan.copy4 inner 4 msg
    let digest ← NativePlan.call (2 <<< 54) 32
    NativePlan.copy4 digest 4 inner
    DigestWindow.fill digest 14 (PathWords.limbs p.digest)

theorem named_front_eq {A : Type} (b : State) (p : RustPaths.Path) (finalizer : Option Key)
    (k : State → PK → Key → Messages → Result A) :
    namedFront b (namedProject p finalizer) k =
      exec (modelFront p finalizer) b (fun _ s => k s p.pk p.digest p.messages) := by
  have i32 : NativePlan.idx 32 = 32#usize := idx_val 32#usize
  have i4 : NativePlan.idx 4 = 4#usize := idx_val 4#usize
  have i0 : NativePlan.idx 0 = 0#usize := idx_val 0#usize
  have width := name_length p finalizer
  have lv := len_name p finalizer
  let a := nameWords (namedProject p finalizer)
  change (selectedWords p finalizer).length = a.len.val at lv
  have sz : a.val.length ≤ 6 := by change a.len.val ≤ 6; omega
  have mult : 8#usize * a.len = ok (NativePlan.idx (8*(selectedWords p finalizer).length)) := by
    obtain ⟨v,hv,eq⟩ := RustYmm.of_spec (Usize.mul_spec (x:=8#usize) (y:=a.len) (by scalar_tac))
    have rel : v.val = 8 * (selectedWords p finalizer).length := by
      rw [lv]
      scalar_tac
    rw [hv,←rel,idx_val]
  rw [namedFront,read_name,bind_ok,mult,bind_ok,modelFront,seq,call]
  apply same; · rfl
  rintro ⟨msg,t⟩
  dsimp only
  rw [seq,whole,← name_contents p finalizer,List.length_map]
  have fromStart := namedLoop (A := A) t a msg 0#usize a.val.length sz (by scalar_tac)
  have zero : (0#usize : Usize).val = 0 := by scalar_tac
  simp only [zero] at fromStart
  rw [fromStart]
  apply same; · rfl
  intro u
  have pkEq : (namedProject p finalizer).pk = p.pk := rfl
  have dEq : (namedProject p finalizer).digest = p.digest := rfl
  have mEq : (namedProject p finalizer).messages = p.messages := rfl
  rw [pkEq,dEq,mEq]
  simp only [prefixBody,sliceKey_eq,bind_ok,with_key,seq,call,copy,idx_val,i32,i4,i0]
  have hx : 1#u64 <<< 54#i32 = ok (NativePlan.word (1 <<< 54)) := rfl
  have hy : 2#u64 <<< 54#i32 = ok (NativePlan.word (2 <<< 54)) := rfl
  rw [hx,bind_ok]
  apply same; · rfl
  intro v;rcases v with ⟨salt,s1⟩
  apply same; · rfl
  intro v;rcases v with ⟨inner,s2⟩
  apply same; · rfl
  intro t1
  apply same; · rfl
  intro t2
  erw [hy,bind_ok]
  apply same; · rfl
  intro v;rcases v with ⟨dig,s3⟩
  apply same; · rfl
  intro t3
  have dl : (PathWords.limbs p.digest).length = 4 := by rw [PathWords.limbs,List.length_map,p.digest.property];rfl
  rw [whole,dl]
  exact (loop1 {s3 with sink := t3} p.digest dig 0#usize 4 (by decide)
    (fun _ z => k z p.pk p.digest p.messages)).symm

def modelSignature (p : RustPaths.Path) (finalizer : Option Key) : NativePlan.Flow Unit := do
  modelFront p finalizer
  let ht ← DigestWindow.load (DigestWindow.tree (DigestWindow.path p))
  let roots ← DigestWindow.forest (DigestWindow.path p) ht
  let node ← NativePlan.crown ht roots
  let s ← forIn [8,8,14].zipIdx (node,ht) (DigestWindow.ascent p)
  DigestWindow.fill s.1 14 ((PathWords.limbs p.pk).drop 4)

theorem named_signature (b : State) (p : RustPaths.Path) (finalizer : Option Key) :
    namedRoot eval b (namedProject p finalizer) =
      exec (modelSignature p finalizer) b checkCount := by
  rw [namedRoot,split_named,named_front_eq,modelSignature,seq]
  congr 1
  funext u v
  simp only [after,seq,load,DigestWindow.path]
  refine same rfl ?_
  intro ht
  refine Eq.trans ?_ (loop2 v p.digest ht (Std.Array.repeat 16#usize none) 0#usize 16
    (by decide) (tail p ht.val))
  refine same rfl ?_
  rintro ⟨s,rs⟩
  exact rest_eq p ht s rs

end
end RustSignature
