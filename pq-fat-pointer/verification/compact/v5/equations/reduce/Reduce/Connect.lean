module
public import Reduce.Control
public import RustLayout.Getters
public import GkrMachine.Run
public import VerifyTape.Run
public import Points.Run
public import LinksOuter.Checked
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge
open Compact.Portable.NativeExit.Layout
noncomputable section

def words (x : E) : RustPackTape.ops.E := (x.c0,x.c1,x.c2)
def element (x : RustPackTape.ops.E) : E := ⟨x.1,x.2.1,x.2.2⟩

def mapVec {α β : Type} (f : α → β) (v : Vec α) : Vec β :=
  Vec.from (v.val.map f) (by simpa using v.property)

def mapResult {α β ε : Type} (f : α → β)
    (run : Result (core.result.Result α ε × rc)) : Step β := do
  let (r,t) ← run
  match r with
  | .Ok x => ok (.Ok (f x),t)
  | .Err _ => ok (.Err 1#u8,t)

def nativeReduction (r : ops.Reduction) : RustReduction.Reduction :=
  ⟨r.point,r.weights,r.selector,r.claim⟩

def shortOpening (o : RustGkrControl.ops.BlakeOpening) : ops.BlakeOpening :=
  ⟨o.point,o.slices⟩

def packedOpening (o : ops.BlakeOpening) : RustPackTape.ops.BlakeOpening :=
  ⟨mapVec words o.point,mapVec words o.slices⟩

def callbacks (cpu : RustGkrControl.Machine.Backend) : Callbacks where
  verify_scaled t r w := mapResult shortOpening
    (RustGkrControl.Machine.verify cpu t (nativeReduction r) w)
  verify c t x o := mapResult (fun (p,s) => (mapVec element p,mapVec element s))
    (RustPackTape.verify ⟨c.high_log,c.block_log,c.groups⟩ t x (packedOpening o))
  verify_points c t x p y := mapResult (mapVec fun (q,z) => (mapVec element q,element z))
    (RustPackPoints.verify_points ⟨c.high_log,c.block_log,c.groups⟩ t x p y)

def circuit (m : RustEval.Window.Machine) : ops.Circuit RustInstance.Instance where
  shape := shapeOf
  log := getters.log
  active := getters.active
  block_log := getters.block_log
  groups := getters.groups
  high_log := getters.high_log
  verify_links ctx t := mapResult id (RustLinksOuter.run m ctx t)

end
end RustReduceStack
