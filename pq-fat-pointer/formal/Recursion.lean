module

public import Mathlib.Data.Fintype.Basic
public import Mathlib.Algebra.Ring.Defs
public import Mathlib.Data.Finset.Card

@[expose] public section

/-!
Composition at the flat / recursive verifier boundary. Instantiate one
model per public shape, arity, version and WHIR profile. The hash functions
include serialization. A collision event therefore also covers ambiguous
encodings. No assumption of global hash injectivity is made.
-/
namespace FatPointer.Recursive

/-- B is the retained transcript capacity, root, committed length and
target. X is a terminal point and F the scalar field. -/
structure Record (B X F : Type) where
  boundary : B
  point : X
  weight : F

structure EndState (X F : Type) where
  point : X
  inner : F
  tail : F
  claim : F

/-- S is a public statement, R the public reduction including roster and
path data, W an opening witness, P the parent proof, D a digest. A failed
native reduction or opening transcript has no output. The verifier is
parameterized by the expected bytecode, independently of the proof. -/
structure Model (n : Nat) (S R B X F W P D : Type) where
  reduce : S → R → Option (B × (X → F))
  walk : B → W → Option (EndState X F)
  childHash : Record B X F → D
  listHash : (Fin n → D) → D
  checkVM : D → P → Prop
  valid : S → Prop

variable {n : Nat} {S R B X F W P D : Type} [Add F] [Mul F]
variable (m : Model n S R B X F W P D)

def closes (e : EndState X F) (weight : F) : Prop :=
  e.claim = (weight + e.inner) * e.tail

/-- The single-proof predicate includes both native reduction and opening.
The terminal basis is evaluated on the point returned by the opening. -/
def Standalone (s : S) (r : R) (w : W) : Prop :=
  ∃ b f e, m.reduce s r = some (b, f) ∧ m.walk b w = some e ∧ closes e (f e.point)

/-- What the outer verifier reconstructs from one public reduction and
the point included in the aggregate certificate. -/
def Rebuild (s : S) (r : R) (c : Record B X F) : Prop :=
  ∃ f, m.reduce s r = some (c.boundary, f) ∧ c.weight = f c.point

/-- What check_flat checks inside the guest. The guest does not know f. -/
def Guest (c : Record B X F) (w : W) : Prop :=
  ∃ e, m.walk c.boundary w = some e ∧ c.point = e.point ∧ closes e c.weight

theorem join_iff (s : S) (r : R) (w : W) :
    Standalone m s r w ↔ ∃ c, Rebuild m s r c ∧ Guest m c w := by
  constructor
  · rintro ⟨b,f,e,hr,hw,hc⟩
    exact ⟨⟨b,e.point,f e.point⟩, ⟨f,hr,rfl⟩, e,hw,rfl,hc⟩
  · rintro ⟨c,⟨f,hr,hf⟩,e,hw,hx,hc⟩
    rw [hf,hx] at hc
    exact ⟨c.boundary,f,e,hr,hw,hc⟩

abbrev Records (n : Nat) (B X F : Type) := Fin n → Record B X F

def digest (cs : Records n B X F) : D := m.listHash (fun i => m.childHash (cs i))

def Executable (d : D) : Prop :=
  ∃ (cs : Records n B X F) (ws : Fin n → W),
    digest m cs = d ∧ ∀ i, Guest m (cs i) (ws i)

/-- Model of acceptance after canonical parsing and shape checks. -/
def Accepts (s : Fin n → S) (rs : Fin n → R) (xs : Fin n → X) (p : P) : Prop :=
  2 ≤ n ∧ n ≤ 8 ∧ ∃ cs : Records n B X F,
    (∀ i, Rebuild m (s i) (rs i) (cs i) ∧ (cs i).point = xs i) ∧
    m.checkVM (digest m cs) p

/-- Completeness is a construction from standalone witnesses and VM
completeness, with the same statements in their original order. -/
theorem complete {s : Fin n → S} {rs : Fin n → R} {ws : Fin n → W}
    (lo : 2 ≤ n) (hi : n ≤ 8)
    (children : ∀ i, Standalone m (s i) (rs i) (ws i))
    (vm : ∀ d, Executable m d → ∃ p, m.checkVM d p) :
    ∃ xs p, Accepts m s rs xs p := by
  classical
  have joined := fun i => (join_iff m _ _ _).mp (children i)
  let cs := fun i => Classical.choose (joined i)
  have hc : ∀ i, Rebuild m (s i) (rs i) (cs i) ∧ Guest m (cs i) (ws i) :=
    fun i => Classical.choose_spec (joined i)
  obtain ⟨p,hp⟩ := vm (digest m cs) ⟨cs,ws,rfl,fun i => (hc i).2⟩
  exact ⟨fun i => (cs i).point,p,lo,hi,cs,fun i => ⟨(hc i).1,rfl⟩,hp⟩

/-- Mismatches are localized to this host record and this guest record,
or to the two ordered vectors of hashes. -/
def Mismatch (a b : Records n B X F) : Prop :=
  ((fun i => m.childHash (a i)) ≠ (fun i => m.childHash (b i)) ∧
    digest m a = digest m b) ∨
  (∃ i, a i ≠ b i ∧ m.childHash (a i) = m.childHash (b i))

omit [Add F] [Mul F] in
theorem bind {a b : Records n B X F} (eq : digest m a = digest m b) :
    a = b ∨ Mismatch m a b := by
  classical
  by_cases hv : (fun i => m.childHash (a i)) = (fun i => m.childHash (b i))
  · by_cases h : ∀ i, a i = b i
    · exact .inl (funext h)
    · obtain ⟨i,hi⟩ := not_forall.mp h
      exact .inr (.inr ⟨i,hi,congrFun hv i⟩)
  · exact .inr (.inl ⟨hv,eq⟩)

/-- The three events are defined on one concrete accepted proof.
Collision witnesses must come from a real matching guest execution. -/
def VMError (d : D) (p : P) : Prop := m.checkVM d p ∧ ¬ Executable m d

def BindingError (a : Records n B X F) : Prop :=
  ∃ (b : Records n B X F) (ws : Fin n → W), digest m a = digest m b ∧
    (∀ i, Guest m (b i) (ws i)) ∧ Mismatch m a b

def FlatError (s : S) (r : R) : Prop :=
  (∃ w, Standalone m s r w) ∧ ¬ m.valid s

/-- If neither VM nor binding fails, recover a standalone witness for
each individual native reduction, in the same order. This is a logical
existence statement, not an efficient cryptographic extractor. -/
theorem recover {a : Records n B X F} {p : P} {s : Fin n → S} {rs : Fin n → R}
    (host : ∀ i, Rebuild m (s i) (rs i) (a i))
    (checked : m.checkVM (digest m a) p)
    (vm : ¬ VMError m (digest m a) p) (bound : ¬ BindingError m a) :
    ∃ ws : Fin n → W, ∀ i, Standalone m (s i) (rs i) (ws i) := by
  classical
  have he : Executable m (digest m a) := by
    by_contra h
    exact vm ⟨checked,h⟩
  obtain ⟨b,ws,eq,run⟩ := he
  rcases bind m eq.symm with same | bad
  · subst b
    exact ⟨ws, fun i => (join_iff m _ _ _).mpr ⟨a i,host i,run i⟩⟩
  · exact False.elim (bound ⟨b,ws,eq.symm,run,bad⟩)

/-- A false aggregate entails a concrete failed component. Theorem does
not assign probabilities to failures or assume cryptographic security. -/
theorem failure_decomposition {s : Fin n → S} {rs : Fin n → R} {xs : Fin n → X} {p : P}
    (accepted : Accepts m s rs xs p) (bad : ¬ ∀ i, m.valid (s i)) :
    ∃ a : Records n B X F,
      (∀ i, Rebuild m (s i) (rs i) (a i) ∧ (a i).point = xs i) ∧
      (VMError m (digest m a) p ∨ BindingError m a ∨ ∃ i, FlatError m (s i) (rs i)) := by
  classical
  obtain ⟨_,_,a,host,hp⟩ := accepted
  refine ⟨a,host,?_⟩
  by_cases hv : VMError m (digest m a) p
  · exact .inl hv
  by_cases hb : BindingError m a
  · exact .inr (.inl hb)
  obtain ⟨ws,children⟩ := recover m (fun i => (host i).1) hp hv hb
  obtain ⟨i,hi⟩ := not_forall.mp bad
  exact .inr (.inr ⟨i,⟨ws i, children i⟩,hi⟩)

end FatPointer.Recursive
