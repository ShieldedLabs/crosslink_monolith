module
public import FlatLink.Controller
public import PathLink
@[expose] public section
namespace FlatLink
open FlatProtocol FlatProtocol.Algebra Compact.Portable RustPilot
noncomputable section

theorem recovered_link (i : Input) (g : Shape) (h : Fits g) :
    controller g ((PathLink.tables (PathReader.expected i)).links i.s i.r (bytes i.hints)) =
      link Algebra.tables g i.s i.r (bytes i.hints) :=
  (controller_correct (PathLink.tables (PathReader.expected i)) g i.s i.r (bytes i.hints) h).trans (PathLink.link_eq i g)

theorem recovered_exact (i : Input) (k : Nat) (hk : k ≤ 1024) (es : List Event) :
    (controller (shape k) ((PathLink.tables (PathReader.expected i)).links
      i.s i.r (bytes i.hints))).run es =
    (link Algebra.tables (shape k) i.s i.r (bytes i.hints)).run es := by
  rw [recovered_link i _ (supported _ hk)]

end
end FlatLink
