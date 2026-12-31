module
public import NamedWorkerPlan

@[expose] public section
namespace RustSignature.PlanFrame
open FlatSpec FlatProtocol FlatProtocol.Algebra PlanCost
set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

def nonFirst (a : Assignment) : Bool := a.call != 0

/-- The new computation replaces the initial message row, retaining
    the prior execution's later assignments in order. -/
def Related (first : List Assignment) (old renamed : Plan) : Prop :=
  old.count = renamed.count ∧ 0 < old.count ∧
    renamed.rules = old.rules.filter nonFirst ++ first

def Preserves {A : Type} (build : Build A) (post : A → Prop) : Prop :=
  ∀ first old renamed, Related first old renamed →
    let l := build.run old
    let r := build.run renamed
    l.1 = r.1 ∧ post l.1 ∧ Related first l.2 r.2

theorem result {A : Type} (x : A) (P : A → Prop) (hx : P x) :
    Preserves (pure x) P := by
  intro first old named related
  exact ⟨rfl,hx,related⟩

theorem seq {A B : Type} {m : Build A} {f : A → Build B}
    {P : A → Prop} {Q : B → Prop} (hm : Preserves m P)
    (hf : ∀ a, P a → Preserves (f a) Q) :
    Preserves (m >>= f) Q := by
  intro first old renamed related
  obtain ⟨same,ok,next⟩ := hm first old renamed related
  simp only [PlanCost.bind,← same]
  exact hf _ ok _ _ _ next

theorem ignore {A B : Type} {m : Build A} {k : Build B} {P : A → Prop} {Q : B → Prop}
    (hm : Preserves m P) (hk : Preserves k Q) : Preserves (m >>= fun _ => k) Q :=
  seq hm (fun _ _ => hk)

def stepOk {B : Type} (ok : B → Prop) : ForInStep B → Prop
  | .done v | .yield v => ok v

theorem loopRel {A B : Type} (xs : List A) (b : B) (f : A → B → Build (ForInStep B))
    (ok : B → Prop) (init : ok b)
    (step : ∀ a b, ok b → Preserves (f a b) (stepOk ok)) : Preserves (forIn xs b f) ok := by
  induction xs generalizing b with
  | nil => rw [List.forIn_nil]; exact result _ _ init
  | cons a xs ih =>
    rw [List.forIn_cons]
    apply seq (step a b init)
    intro v hv
    cases v with
    | done z => exact result _ _ hv
    | yield z => exact ih z hv

theorem assignRel (i j : Nat) (src : Source) (hi : 0 < i) :
    Preserves (assign i j src) fun _ => True := by
  intro first old renamed rel
  obtain ⟨eq,pos,rules⟩ := rel
  refine ⟨rfl,trivial,eq,pos,?_⟩
  change ⟨i,j,src⟩ :: renamed.rules =
    (⟨i,j,src⟩ :: old.rules).filter nonFirst ++ first
  simp [List.filter_cons,nonFirst, show i ≠ 0 by omega, rules]

theorem fixRel (i j n : Nat) (bs : Bytes) (hi : 0 < i) :
    Preserves (Algebra.fix i j n bs) fun _ => True := by
  simp only [Algebra.fix,Std.Legacy.Range.forIn_eq_forIn_range']
  apply loopRel (ok := fun _ => True) _ _ _ trivial
  intro a u _
  exact ignore (assignRel i (j+a) _ hi) (result _ _ trivial)

theorem copyRel (i j n src : Nat) (hi : 0 < i) :
    Preserves (Algebra.copy i j n src) fun _ => True := by
  simp only [Algebra.copy,Std.Legacy.Range.forIn_eq_forIn_range']
  apply loopRel (ok := fun _ => True) _ _ _ trivial
  intro a u _
  exact ignore (assignRel i (j+a) _ hi) (result _ _ trivial)

theorem callRel (key : Bytes) (counter len : Nat) (bound : len ≤ 64) :
    Preserves (Algebra.call key counter len) (0 < ·) := by
  intro first old renamed related
  obtain ⟨n,base⟩ := old
  obtain ⟨m,updated⟩ := renamed
  obtain ⟨hn,pos,hr⟩ := related
  change n = m at hn
  change 0 < n at pos
  change updated = base.filter nonFirst ++ first at hr
  subst m
  rw [← RustCall.callWith_eq]
  rw [RustCall.call_model _ _ _ _ _ _ (by omega) (by omega),
    RustCall.call_model _ _ _ _ _ _ (by omega) (by omega)]
  refine ⟨rfl,pos,rfl,by change 0 < n+1; omega,?_⟩
  dsimp only
  have keep (j : Nat) (x : Source) : nonFirst ⟨n,j,x⟩ = true := by
    simp [nonFirst, show n ≠ 0 by omega]
  rw [RustCall.suffixRules,RustCall.suffixRules,List.filter_cons,keep,List.filter_cons,keep,
    List.filter_append,List.filter_map]
  simp only [Function.comp_def,keep,List.filter_true]
  split <;> simp [RustCall.keyRules,keep,hr,List.append_assoc]

theorem pathRel (key : Bytes) (prev index base shift height : Nat) (hp : 0 < prev) :
    Preserves (Algebra.path key prev index base shift height) (0 < ·) := by
  simp only [Algebra.path,Std.Legacy.Range.forIn_eq_forIn_range']
  apply loopRel (ok := (0 < ·)) _ _ _ hp
  intro h node _
  apply seq (callRel _ _ _ (by decide))
  intro i hi
  exact ignore (copyRel _ _ _ _ hi) (result _ _ hi)


def Positive (nodes : Nodes) : Prop :=
  ∀ x ∈ nodes, ∃ i, x = some i ∧ 0 < i

theorem childrenRel (nodes : Nodes) (i j k : Nat) (u : PUnit) (hi : 0 < i) :
    Preserves (childrenLoop nodes i j k u) (stepOk fun _ => True) := by
  unfold childrenLoop
  split
  · exact ignore (copyRel _ _ _ _ hi) (result _ _ trivial)
  · exact result _ _ trivial

theorem parentRel (key : Bytes) (base shift level j : Nat) (nodes parents : Nodes)
    (hp : Positive parents) :
    Preserves (parent key base shift level nodes j parents) (stepOk Positive) := by
  unfold parent
  apply seq (callRel _ _ _ (by decide))
  intro i hi
  have children : Preserves (forIn [:4] PUnit.unit (childrenLoop nodes i j)) fun _ => True := by
    rw [Std.Legacy.Range.forIn_eq_forIn_range']
    exact loopRel _ _ _ _ trivial (fun k u _ => childrenRel nodes i j k u hi)
  apply ignore children
  apply result
  intro x mem
  rcases List.mem_cons.mp mem with rfl | mem
  · exact ⟨i,rfl,hi⟩
  · exact hp x mem

theorem levelRel (key : Bytes) (base shift l : Nat) (nodes : Nodes) :
    Preserves (PlanCost.level key base shift l nodes) (stepOk Positive) := by
  unfold PlanCost.level
  rw [Std.Legacy.Range.forIn_eq_forIn_range']
  apply seq (loopRel _ _ _ Positive (by simp [Positive]) (fun j parents hp => parentRel key base shift l j nodes parents hp))
  intro ps hp
  apply result
  intro x mem
  exact hp _ (List.mem_reverse.mp mem)

theorem levelsRel (key : Bytes) (base shift : Nat) (ls : List Nat) (nodes : Nodes)
    (init : ls = [] → Positive nodes) :
    Preserves (forIn ls nodes (PlanCost.level key base shift)) Positive := by
  cases ls with
  | nil => rw [List.forIn_nil]; exact result _ _ (init rfl)
  | cons l ls =>
    rw [List.forIn_cons]
    apply seq (levelRel key base shift l nodes)
    intro step h
    cases step with
    | done ps => exact result _ _ h
    | yield ps => exact loopRel _ _ _ _ h (fun l ps _ => levelRel key base shift l ps)

theorem levelsLen (key : Bytes) (base shift : Nat) (ls : List Nat) (nodes : Nodes) (p : Plan) :
    ((forIn ls nodes (PlanCost.level key base shift)).run p).1.length =
      ls.foldl (fun n (_ : Nat) => n / 4) nodes.length := by
  induction ls generalizing nodes p with
  | nil => rw [List.forIn_nil,ret]; rfl
  | cons l ls ih =>
    obtain ⟨ps,first,len,_⟩ := level_count key base shift l nodes p
    rw [List.forIn_cons,bind,first,ih,len,List.foldl_cons]

theorem quadRel (key : Bytes) (nodes : Nodes) (base shift depth : Nat)
    (hd : 0 < depth) (bound : 0 < (List.range' 0 depth).foldl (fun n _ => n / 4) nodes.length) :
    Preserves (Algebra.quad key nodes base shift depth) (0 < ·) := by
  rw [quad_eq,Std.Legacy.Range.forIn_eq_forIn_range']
  have size : ([:depth] : Std.Legacy.Range).size = depth := by simp [Std.Legacy.Range.size]
  rw [size]
  intro first old renamed related
  have init : List.range' 0 depth = [] → Positive nodes := by
    intro empty
    have len := congrArg List.length empty
    simp only [List.length_range',List.length_nil] at len
    omega
  have exactLength := levelsLen key base shift (List.range' 0 depth) nodes old
  obtain ⟨same,good,rel⟩ := levelsRel key base shift (List.range' 0 depth) nodes init first old renamed related
  rw [PlanCost.bind,PlanCost.bind,PlanCost.ret,PlanCost.ret, ← same]
  refine ⟨rfl,?_,rel⟩
  generalize h : ((forIn (List.range' 0 depth) nodes (PlanCost.level key base shift)).run old).1 = out at good exactLength ⊢
  cases out with
  | nil => simp at exactLength; omega
  | cons head rest =>
    obtain ⟨i,rfl,hi⟩ := good head (by simp)
    exact hi


theorem withPost {A : Type} {f : Build A} {P : A → Prop} (hf : Preserves f fun _ => True)
    (extra : ∀ p, P (f.run p).1) : Preserves f P := by
  intro first old renamed h
  have rel := hf first old renamed h
  exact ⟨rel.1,extra _,rel.2.2⟩

theorem forsRel (pk : Bytes) (packed ht t : Nat) (roots : Nodes) :
    Preserves (PlanCost.fors pk packed ht t roots) (stepOk fun _ => True) := by
  unfold PlanCost.fors
  apply seq (callRel _ _ _ (by decide))
  intro leaf pos
  apply seq (pathRel _ _ _ _ _ _ pos)
  intro r _
  exact result _ _ trivial

theorem wotsStepRel (pk : Bytes) (base c j : Nat) (prev : Option Nat) :
    Preserves (PlanCost.step pk base c j prev) (stepOk fun _ => True) := by
  unfold PlanCost.step
  apply seq (callRel _ _ _ (by decide))
  intro i pos
  split
  · apply ignore (copyRel _ _ _ _ pos)
    exact result _ _ trivial
  · exact result _ _ trivial

theorem chainRel (pk : Bytes) (base : Nat) (x : Nat × Nat) (heads : Nodes) :
    Preserves (PlanCost.chain pk base x heads) (stepOk fun _ => True) := by
  rcases x with ⟨d,c⟩
  dsimp only [PlanCost.chain]
  rw [Std.Legacy.Range.forIn_eq_forIn_range']
  apply seq (loopRel _ _ _ (fun _ => True) trivial (fun j prev _ => wotsStepRel pk base c j prev))
  intro l _
  exact result _ _ trivial

theorem layerRel (pk hints : Bytes) (x s : Nat × Nat) (hs : 0 < s.1) :
    Preserves (PlanCost.layer pk hints x s) (stepOk fun z => 0 < z.1) := by
  rcases x with ⟨height,l⟩
  unfold PlanCost.layer
  apply ignore (fixRel _ _ _ _ hs)
  apply seq (P := fun heads => heads.length = 64)
  · apply withPost
    · exact loopRel _ _ _ (fun _ => True) trivial (fun x v _ => chainRel pk _ x v)
    · intro p
      exact (chains_count _ _ _ p).1
  intro heads len
  apply seq (quadRel _ _ _ _ _ (by decide) (by rw [List.length_reverse,len]; decide))
  intro node pos
  apply seq (pathRel _ _ _ _ _ _ pos)
  intro last hlast
  exact result _ _ hlast

def rest (pk hints : Bytes) : Build Unit := do
  let packed := low 32 hints
  let ht := packed >>> 176 % 2^30
  let roots ← forIn [:16] [] (PlanCost.fors pk packed ht)
  let node ← Algebra.quad pk roots.reverse (7*2^54+ht*16) 2 2
  let s ← forIn [8,8,14].zipIdx (node,ht) (PlanCost.layer pk hints)
  Algebra.fix s.1 14 2 (pk.drop 32)

theorem restRel (pk hints : Bytes) : Preserves (rest pk hints) fun _ => True := by
  unfold rest
  apply seq (P := fun roots => roots.length = 16)
  · apply withPost
    · rw [Std.Legacy.Range.forIn_eq_forIn_range']
      exact loopRel _ _ _ (fun _ => True) trivial (fun t v _ => forsRel pk _ _ t v)
    · intro p
      exact (fors_count _ _ _ _ p).1
  intro roots len
  apply seq (quadRel _ _ _ _ _ (by decide) (by rw [List.length_reverse,len]; decide))
  intro node pos
  apply seq (loopRel _ _ _ (fun x => 0 < x.1) pos (fun x s h => layerRel pk hints x s h))
  intro s hs
  exact fixRel _ _ _ _ hs


def nameWrites (bs : Bytes) (column : Nat) : List Assignment :=
  [3,2,1,0].map (fun i => ⟨0,column+i,.literal (low 8 (bs.drop (8*i)))⟩)

def firstNamed (id finalizer : Bytes) : List Assignment :=
  nameWrites finalizer 4 ++
  [⟨0,13,.literal (32+27*2^32)⟩,⟨0,12,.literal 0⟩] ++
  [11,10,9,8].map (fun i => ⟨0,i,.literal 0⟩) ++ nameWrites id 0

def message (id finalizer : Bytes) (n : Nat) : Build Unit := do
  let row ← Algebra.call id 0 (8*n)
  Algebra.fix row 4 n finalizer

theorem messageNamed (id finalizer : Bytes) : (message id finalizer 4).run {} =
    ((),⟨1,firstNamed id finalizer⟩) := by
  rw [message,bind,← RustCall.callWith_eq,
    RustCall.call_model _ _ _ _ _ _ (by decide) (by decide)]
  simp only [Algebra.fix,Std.Legacy.Range.forIn_eq_forIn_range',Std.Legacy.Range.size]
  rfl

theorem messageLegacy (id key : Bytes) :
    ((message id key 6).run {}).2.count = 1 ∧
    (((message id key 6).run {}).2.rules.filter nonFirst) = [] := by
  rw [message,bind,← RustCall.callWith_eq,
    RustCall.call_model _ _ _ _ _ _ (by decide) (by decide)]
  simp only [Algebra.fix,Std.Legacy.Range.forIn_eq_forIn_range',Std.Legacy.Range.size]
  exact ⟨rfl,rfl⟩

def afterMessage (key hints : Bytes) (row : Nat) : Build Unit := do
  let salt ← Algebra.call key (2^54) 32
  let inner ← Algebra.call key 0 32
  Algebra.copy inner 0 4 salt
  Algebra.copy inner 4 4 row
  let digest ← Algebra.call key (2*2^54) 32
  Algebra.copy digest 4 4 inner
  Algebra.fix digest 14 4 hints
  rest key hints

theorem afterMessageRel (key hints : Bytes) (row : Nat) :
    Preserves (afterMessage key hints row) fun _ => True := by
  unfold afterMessage
  apply seq (callRel _ _ _ (by decide))
  intro salt _
  apply seq (callRel _ _ _ (by decide))
  intro inner pos
  apply ignore (copyRel _ _ _ _ pos)
  apply ignore (copyRel _ _ _ _ pos)
  apply seq (callRel _ _ _ (by decide))
  intro digest h
  apply ignore (copyRel _ _ _ _ h)
  apply ignore (fixRel _ _ _ _ h)
  exact restRel _ _

theorem splitNamed (id key hints finalizer : Bytes) (n : Nat) (hn : n ≤ 6) :
    (specNamed id key hints finalizer n).run {} =
    ((message id finalizer n >>= fun _ => afterMessage key hints 0).run {}) := by
  have first : ((Algebra.call id 0 (8*n)).run {}).1 = 0 := by
    rw [← RustCall.callWith_eq, RustCall.call_model _ _ _ _ _ _ (by omega) (by omega)]
  have flatten : specNamed id key hints finalizer n =
      (Algebra.call id 0 (8*n) >>= fun row =>
        Algebra.fix row 4 n finalizer >>= fun _ => afterMessage key hints row) := by
    simp only [specNamed,specNameFront,afterMessage,rest,bind_assoc]
  rw [flatten]
  unfold message
  rw [bind_assoc]
  simp only [PlanCost.bind,first]

/-- The release changes only row zero. In particular the existing
    flat reference plan's arbitrary input keys and hints are retained. -/
theorem replace_named (id key hints finalizer : Bytes) :
    let old := ((Algebra.signature id key hints).run {}).2
    ((specNamed id key hints finalizer 4).run {}).2 =
      ⟨old.count, old.rules.filter nonFirst ++ firstNamed id finalizer⟩ := by
  let old := ((message id key 6).run {}).2
  let named := ((message id finalizer 4).run {}).2
  have before : (Algebra.signature id key hints).run {} = (afterMessage key hints 0).run old := by
    rw [← specLegacy id key hints,splitNamed _ _ _ _ 6 (by decide),PlanCost.bind]
  have after : (specNamed id key hints finalizer 4).run {} = (afterMessage key hints 0).run named := by
    rw [splitNamed _ _ _ _ 4 (by decide),PlanCost.bind]
  simp only [before,after]
  have h : Related (firstNamed id finalizer) old named := by
    obtain ⟨len,empty⟩ := messageLegacy id key
    change old.count = 1 at len
    change old.rules.filter nonFirst = [] at empty
    have named_eq : named = ⟨1,firstNamed id finalizer⟩ := congrArg Prod.snd (messageNamed id finalizer)
    exact ⟨len.trans (congrArg Plan.count named_eq).symm,by omega,by rw [named_eq,empty]; rfl⟩
  have rel := ((afterMessageRel key hints 0) _ _ _ h).2.2
  have counts := rel.1
  have rules := rel.2.2
  let o := ((afterMessage key hints 0).run old).2
  let n := ((afterMessage key hints 0).run named).2
  change o.count = n.count at counts
  change n.rules = o.rules.filter nonFirst ++ firstNamed id finalizer at rules
  change n = ⟨o.count, o.rules.filter nonFirst ++ firstNamed id finalizer⟩
  rw [counts,←rules]

end RustSignature.PlanFrame
