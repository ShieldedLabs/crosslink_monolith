import MetalHost
import MetalSource

open MetalChain Blake3Chunk Aeneas.Std Launch

private def bytes (salt n : Nat) : Bytes :=
  List.ofFn fun i : Fin n =>
    UInt8.ofNat (salt + 73 * i.val + i.val * i.val + 31 * (i.val / 7) + 17 * (i.val / 251))

private def hex (data : Bytes) : String :=
  String.ofList (data.flatMap fun x => [digit (x.toNat / 16), digit (x.toNat % 16)])

private def usize (n : Nat) : Usize := ⟨BitVec.ofNat _ n⟩

private def packed (cv : CV) : Aeneas.Std.Array U32 8#usize :=
  Aeneas.Std.Array.from (cv.toList.map fun x => ⟨x⟩) (by simp)

private def check (n k : Nat) (parent : Bool) : IO Unit := do
  let salt := 53 * k + 97 * n
  let offset := if parent then 0 else ((k + 2 * n) % 5) * 4
  let first := if parent then 0 else k + n
  let key := bytes (salt + 1) 32
  let pre := bytes (salt + 2) (k * 64)
  let data := bytes (salt + 3) (offset + 3 * n * 64)
  let cv := packed (resume k (load 8 key) true pre)
  let t : Tree := ⟨(), ⟨usize (n * 64), cv, k == 0⟩, Aeneas.Std.Array.from [11#u64, 12#u64] (by simp)⟩
  let plan := if parent then t.parents cv 6#usize else
    t.leaves 10#u64 (usize offset) (usize first) 3#usize
  let .ok c := Aeneas.Std.Result.match plan | throw <| IO.userError "launch failed"
  let kind := if parent then "parent" else "leaf"
  unless (Host.launched c data 3).isNone do throw <| IO.userError "guard failed"
  for tid in [:3] do
    let row := (data.drop (offset + tid * n * 64)).take (n * 64)
    let some expected := keyed key (pre ++ row) | throw <| IO.userError "bad shape"
    let some output := Host.launched c data tid | throw <| IO.userError "skipped row"
    unless write output == expected do throw <| IO.userError "wrong digest"
    let fields := [n, k, tid, c.input.val, c.input_offset.val, c.output.val, c.output_offset.val,
      c.params.blocks.val, c.params.start.val, c.params.count.val, c.threads.val]
    IO.println <| String.intercalate "\t" ([kind] ++ fields.map toString ++
      [hex (write (Host.words c.cv)), hex expected])

def main (args : List String) : IO Unit := do
  match args with
  | ["source"] => IO.print (render shader)
  | [] =>
    for n in [1:9] do
      for k in [:17 - n] do check n k false
    check 1 0 true
  | _ => throw <| IO.userError "expected no arguments or source"
