import Lean

/-!
Export the same kernel declarations as Audit, plus inductives and generated constants.
This program runs on an already built project. It supplies evidence for review, never
an axiom or a proof. Use the pinned official Lean to load the *private* module data.
The JSON lines are consumed by ../verification/inventory/index.py.
-/

open Lean
namespace DeclarationExport

-- Components distinguish a numeric suffix from a string containing digits. Display
-- names alone are unsuitable as an encoding for the kernel's Name type.
private def nameKey (n : Name) : Json := toJson (go n [])
where
  go : Name → List Json → List Json
    | .anonymous, out => out
    | .str p s, out => go p (toJson s :: out)
    | .num p n, out => go p (toJson n :: out)

private def universeKey (params : List Name) : Level → Except String Json
  | .zero => pure (toJson 0)
  | .param p => do
    let some i := params.idxOf? p | throw s!"undeclared universe {p}"
    return .arr #["param", toJson i]
  | .succ u => do return .arr #["succ", ← universeKey params u]
  | .max u v => do return .arr #["max", ← universeKey params u, ← universeKey params v]
  | .imax u v => do return .arr #["imax", ← universeKey params u, ← universeKey params v]
  | .mvar _ => throw "unresolved universe variable"

-- Encode nodes in deterministic post-order. Keep sharing to avoid expanding a proof
-- into an exponential tree. Both maps check key equality on a collision. No Lean
-- hash code goes into the fingerprint. Ignore binder spelling and source metadata.
private structure Graph where
  memo : ExprStructMap Nat := {}
  intern : Std.HashMap String Nat := {}
  nodes : Array Json := #[]

private abbrev Encode := StateT Graph (Except String)

private partial def visit (params : List Name) (e : Expr) : Encode Nat := do
  if let some i := (← get).memo[ExprStructEq.mk e]? then return i
  let sub := fun x => toJson <$> visit params x
  let node : Json ← match e with
    | .bvar i => pure (.arr #["var", toJson i])
    | .sort u => do pure (.arr #["sort", ← universeKey params u])
    | .const n us => do pure (.arr #["const", nameKey n, toJson (← (us.mapM (universeKey params) : Except String (List Json)))])
    | .app f a => do pure (.arr #["app", ← sub f, ← sub a])
    | .lam _ t b bi => do pure (.arr #["lam", toJson (reprStr bi), ← sub t, ← sub b])
    | .forallE _ t b bi => do pure (.arr #["forall", toJson (reprStr bi), ← sub t, ← sub b])
    | .letE _ t v b nd => do pure (.arr #["let", toJson nd, ← sub t, ← sub v, ← sub b])
    | .lit (.natVal n) => pure (.arr #["nat", toJson (toString n)])
    | .lit (.strVal s) => pure (.arr #["str", toJson s])
    | .proj n i b => do pure (.arr #["proj", nameKey n, toJson i, ← sub b])
    | .mdata _ b => return ← visit params b
    | .mvar _ | .fvar _ => throw "open expression"
  let key := node.compress
  let i ← match (← get).intern[key]? with
    | some i => pure i
    | none => do
      let i := (← get).nodes.size
      modify fun g => { g with intern := g.intern.insert key i, nodes := g.nodes.push node }
      pure i
  modify fun g => { g with memo := g.memo.insert e i }
  return i

private def term (params : List Name) (e : Expr) : Except String Json := do
  let (root, g) ← (visit params e).run {}
  return .arr #[toJson root, .arr g.nodes]

private def kind : ConstantInfo → String
  | .thmInfo _ => "theorem"
  | .defnInfo _ => "def"
  | .opaqueInfo _ => "opaque"
  | .inductInfo _ => "inductive"
  | .ctorInfo _ => "ctor"
  | .recInfo _ => "recursor"
  | .axiomInfo _ => "axiom"
  | .quotInfo _ => "quotient"

-- In particular, changing the fields of a structure changes its constructor,
-- although the type of the structure itself can remain simply `Type`.
private def body (c : ConstantInfo) : Except String (Json × NameSet) := do
  match c with
  | .inductInfo i =>
    return (.arr #[toJson i.numParams, toJson i.numIndices, toJson i.numNested,
      toJson i.isRec, toJson i.isReflexive, toJson (i.all.map nameKey), toJson (i.ctors.map nameKey)],
      .ofList (i.ctors ++ i.all))
  | .ctorInfo i =>
    return (.arr #[nameKey i.induct, toJson i.cidx, toJson i.numParams, toJson i.numFields],
      .ofList [i.induct])
  | .recInfo r =>
    let mut deps : NameSet := .ofList r.all
    let mut rules := #[]
    for rule in r.rules do
      deps := deps.insert rule.ctor ++ rule.rhs.getUsedConstantsAsSet
      rules := rules.push (Json.arr #[nameKey rule.ctor, toJson rule.nfields, ← term c.levelParams rule.rhs])
    return (.arr #[toJson r.numParams, toJson r.numIndices, toJson r.numMotives, toJson r.numMinors,
      toJson r.k, toJson (r.all.map nameKey), .arr rules], deps)
  | _ =>
    if let some v := c.value? (allowOpaque := true) then
      return (← term c.levelParams v, v.getUsedConstantsAsSet)
    return (.null, {})

private def pp (e : Expr) : MetaM String := do
  return (← Meta.ppExpr e).pretty 100

private def record (mod : Name) (localMods : NameSet) (c : ConstantInfo) : MetaM Json := do
  let (value, deps) ← ofExcept (body c)
  let isProof := c.isTheorem
  let key := Json.arr #[nameKey c.name, toJson (kind c), toJson c.numLevelParams, toJson c.isUnsafe,
    toJson c.isPartial, ← ofExcept (term c.levelParams c.type), if isProof then .null else value]
  let types := c.type.getUsedConstantsAsSet
  let env ← getEnv
  let mut external := #[]
  for dep in types ++ deps do
    let some idx := env.getModuleIdxFor? dep | throwError "Unresolved {dep} in {c.name}"
    let owner := env.header.moduleNames[idx.toNat]!
    unless localMods.contains owner do
      external := external.push (toString dep, toJson owner)
  let range ← findDeclarationRanges? c.name
  let pretty ← if isProof then pure none else (c.value? true).mapM pp
  let deps := deps.toArray
  return Json.mkObj [
    ("name", toJson c.name), ("module", toJson mod), ("kind", toJson (kind c)),
    ("line", toJson (range.map (·.range.pos.line))), ("endLine", toJson (range.map (·.range.endPos.line))),
    ("private", toJson (isPrivateName c.name)), ("unsafe", toJson c.isUnsafe), ("partial", toJson c.isPartial),
    ("type", toJson (← pp c.type)), ("value", toJson pretty),
    ("typeDeps", toJson types.toArray),
    ("valueDeps", toJson (if isProof then #[] else deps)),
    ("proofDeps", toJson (if isProof then deps else #[])),
    ("external", Json.mkObj external.toList), ("axioms", toJson (← collectAxioms c.name)),
    ("key", key), ("proof", if isProof then value else .null)]

-- Lean can realize an equation or simplifier congruence lemma independently
-- in two imports. Require matching types and proofs, no source declaration,
-- a reference to the parent, and identification by the relevant Lean extension.
private def sameGenerated (a b : ConstantInfo) : MetaM Bool := do
  let .thmInfo x := a | return false
  let .thmInfo y := b | return false
  unless x == y && x.type.equal y.type && x.value.equal y.value do return false
  if (← findDeclarationRanges? x.name).isSome then return false
  let env ← getEnv
  if x.name == Name.str x.name.getPrefix Meta.congrSimpSuffix then
    return x.type.getUsedConstants.contains x.name.getPrefix &&
      (Meta.congrKindsExt.find? env x.name).isSome
  let some (parent, suffix) := Meta.declFromEqLikeName env x.name | return false
  unless x.name.getPrefix == parent && x.type.getUsedConstants.contains parent do return false
  if suffix == Meta.unfoldThmSuffix then
    return (← Meta.getUnfoldEqnFor? parent) == some x.name
  let some eqs ← Meta.getEqnsFor? parent | return false
  return eqs.contains x.name

private def write (mods : List Name) : MetaM Unit := do
  let env ← getEnv
  let localMods : NameSet := .ofList mods
  let mut counts := #[]
  let mut origins : NameMap (ConstantInfo × List Name) := {}
  for mod in mods do
    let some idx := env.getModuleIdx? mod | throwError "Missing {mod}"
    let constants := env.header.moduleData[idx.toNat]!.constants
    for c in constants do
      let mut others := []
      if let some (prev, files) := origins.find? c.name then
        unless !files.contains mod && (← sameGenerated prev c) do
          throwError "Unexpected duplicate {c.name} in {mod} and {files}"
        others := files
      origins := origins.insert c.name (c, mod :: others)
    counts := counts.push (toString mod, toJson constants.size)
  for (_, (c, files)) in origins do
    let mod :: rest := files.mergeSort (fun a b => toString a < toString b)
      | throwError "No source for {c.name}"
    let mut row ← record mod localMods c
    unless rest.isEmpty do
      row := row.setObjVal! "alsoIn" (toJson rest)
      let field := if c.name == Name.str c.name.getPrefix Meta.congrSimpSuffix then
        "congruenceFor" else "equationFor"
      row := row.setObjVal! field (toJson c.name.getPrefix)
    IO.println row.compress
  IO.println (Json.mkObj [("counts", Json.mkObj counts.toList)]).compress

end DeclarationExport

-- Like the Lean frontend this standalone process imports once, retains the
-- environment until exit, and needs initialized extensions for source ranges.
unsafe def main (args : List String) : IO Unit := do
  let mods := args.map String.toName
  if mods.isEmpty || mods.eraseDups.length != mods.length then
    throw <| IO.userError "expected a nonempty list of distinct modules"
  initSearchPath (← findSysroot)
  enableInitializersExecution
  let mods := mods.mergeSort Name.lt
  let imports := mods.toArray.map fun mod => ({ module := mod } : Import)
  let env ← importModules (loadExts := true) (leakEnv := true) imports {}
  let opts := ({} : Options) |>.set `maxHeartbeats 0 |>.set `pp.maxSteps 100000
    -- The Aeneas custom do printer indexes fully applied casesOn arguments
    -- even in partial applications emitted by Lean for generated recursors.
    |>.set `Aeneas.customDoElab false
    |>.set `pp.deepTerms true |>.set `pp.fullNames true |>.set `pp.funBinderTypes true
  ({env, opts} : PPContext).runMetaM (DeclarationExport.write mods)
