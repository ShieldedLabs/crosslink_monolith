import Lean
import NamedPrefix

open Lean

run_cmd do
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for declaration in [``NamedRoster.FirstPass.walk, ``NamedRoster.FirstPass.compare,
      ``NamedRoster.FirstPass.verify_for, ``NamedRoster.NativeSolverEntry.correspondence,
      ``NamedRoster.PublicVerifier.standalone, ``NamedRoster.PublicVerifier.contextual,
      ``NamedRoster.ReleaseSuffix.law, ``NamedRoster.ReleaseSuffix.verify_for,
      ``NamedRoster.Prefix.later_rules, ``NamedRoster.Prefix.verify_for] do
    for axiomName in ← collectAxioms declaration do
      unless allowed.contains axiomName do
        throwError "Unexpected axiom {axiomName} in {declaration}"

#print axioms NamedRoster.FirstPass.walk
#print axioms NamedRoster.FirstPass.compare
#print axioms NamedRoster.FirstPass.verify_for
#print axioms NamedRoster.NativeSolverEntry.correspondence
#print axioms NamedRoster.PublicVerifier.standalone
#print axioms NamedRoster.PublicVerifier.contextual
#print axioms NamedRoster.ReleaseSuffix.law
#print axioms NamedRoster.ReleaseSuffix.verify_for
#print axioms NamedRoster.Prefix.later_rules
#print axioms NamedRoster.Prefix.verify_for
