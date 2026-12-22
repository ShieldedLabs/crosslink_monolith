module

public import MetalProgram
public meta import Lean.Elab.Term

-- Match include_str's relative path convention. Retain every empty line,
-- including the final one. Chunking keeps kernel reduction bounded.
open Lean in
elab "metal_lines% " arg:str : term => do
  let ctx ← readThe Lean.Core.Context
  let some dir := (System.FilePath.mk ctx.fileName).parent
    | throwError "expected an absolute module path"
  let source ← IO.FS.readFile (dir / arg.getString)
  return toExpr (source.splitOn "\n")

/-! The closed printer pins all text, including the fixed loop skeleton
and the Metal buffer declarations. The mathematical interpretation of that
skeleton is an explicit trust boundary. No compiler is invoked. -/

@[expose] public section
namespace MetalChain
open Blake3Chunk

/-- Fixed-width hexadecimal words and decimal constants for this grammar.
Use transparent definitions so the kernel can evaluate the exact text. -/
def digit (n : Nat) : Char :=
  Char.ofNat (if n < 10 then 48 + n else 55 + n)

def num (n : Nat) : String :=
  if n < 10 then String.ofList [digit n] else String.ofList [digit (n / 10), digit (n % 10)]

def hexWord (x : Word) : String :=
  let nibble := fun k => digit (x.toNat / 16 ^ k % 16)
  String.ofList ['0', 'x', nibble 7, nibble 6, nibble 5, nibble 4, nibble 3, nibble 2, nibble 1, nibble 0, 'u']

def join (sep : String) : List String → String
  | [] => ""
  | [x] => x
  | x :: y :: t => x ++ sep ++ join sep (y :: t)

def reg : Register → String
  | .a => "v[a]"
  | .b => "v[b]"
  | .c => "v[c]"
  | .d => "v[d]"

def arg : Addend → String
  | .none => ""
  | .x => " + x"
  | .y => " + y"

def showOp : Op → String
  | .add i j k => "    " ++ reg i ++ " = " ++ reg i ++ " + " ++ reg j ++ arg k ++ ";"
  | .rotate i j n => "    " ++ reg i ++ " = rotate(" ++ reg i ++ " ^ " ++ reg j ++
      ", " ++ num n ++ "u);"

def showCall (k : Call) : String :=
  "        g(v, " ++ join ", " ([k.a, k.b, k.c, k.d].map (num ·.val)) ++
    ", mm[s[" ++ num k.x.val ++ "]], mm[s[" ++ num k.y.val ++ "]]);"

def showRow (row : Row) : String :=
  "    {" ++ join ", " (row.toList.map (num ·.val)) ++ "},"

def decimal (x : Word) : String := num x.toNat ++ "u"

def renderLines (p : Program) : List String :=
  let ivWords := p.initial.toList.map hexWord
  ["// Standard BLAKE3 compression for keyed single-chunk hashes of whole 64-byte",
   "// blocks: the leaf images and 64-byte parent nodes of a WHIR Merkle tree.",
   "#include <metal_stdlib>",
   "using namespace metal;",
   "",
   "constant uint IV[8] = {" ++ join ", " (ivWords.take 4) ++ ",",
   "                       " ++ join ", " (ivWords.drop 4) ++ "};",
   "constant uchar MSG_SCHEDULE[7][16] = {"] ++
  p.schedule.toList.map showRow ++
  ["};", "",
   "constant uint CHUNK_START = " ++ decimal p.start ++ ";",
   "constant uint CHUNK_END = " ++ decimal p.stop ++ ";",
   "constant uint ROOT = " ++ decimal p.root ++ ";",
   "constant uint KEYED_HASH = " ++ decimal p.keyed ++ ";", "",
   "inline void g(thread uint* v, uint a, uint b, uint c, uint d, uint x, uint y) {"] ++
  p.mix.map showOp ++
  ["}",
   "",
   "// One full block with chunk counter zero. Leaves the chaining value in cv.",
   "inline void compress(thread uint* cv, const device uint* m, uint flags) {",
   "    uint v[16] = {cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],",
   "                  IV[0], IV[1], IV[2], IV[3], 0u, 0u, 64u, flags};",
   "    uint mm[16];",
   "    for (uint i = 0; i < 16; i++) mm[i] = m[i];",
   "    for (uint r = 0; r < 7; r++) {",
   "        constant uchar* s = MSG_SCHEDULE[r];"] ++
  p.calls.map showCall ++
  ["    }",
   "    for (uint i = 0; i < 8; i++) cv[i] = v[i] ^ v[i + 8];",
   "}",
   "",
   "struct Params {",
   "    uint blocks;      // 64-byte blocks per input",
   "    uint start;       // CHUNK_START on the first block, or 0 after a prefix",
   "    uint count;       // inputs",
   "};",
   "",
   "// One thread per input of `blocks` whole blocks, continuing from the key or",
   "// prefix chaining value `cv`. The last block carries CHUNK_END and ROOT.",
   "kernel void chain(const device uint* data [[buffer(0)]],",
   "                  device uint* out [[buffer(1)]],",
   "                  constant uint* cv_in [[buffer(2)]],",
   "                  constant Params& p [[buffer(3)]],",
   "                  uint tid [[thread_position_in_grid]]) {",
   "    if (tid >= p.count) return;",
   "    uint cv[8];",
   "    for (uint i = 0; i < 8; i++) cv[i] = cv_in[i];",
   "    const device uint* m = data + tid * p.blocks * 16;",
   "    for (uint b = 0; b < p.blocks; b++) {",
   "        uint flags = KEYED_HASH | (b == 0 ? p.start : 0u)",
   "                   | (b + 1 == p.blocks ? (CHUNK_END | ROOT) : 0u);",
   "        compress(cv, m + 16 * b, flags);",
   "    }",
   "    for (uint i = 0; i < 8; i++) out[tid * 8 + i] = cv[i];",
   "}",
   ""]

def metalLines : List String := metal_lines% "../../engine/metal/src/blake3.metal"

set_option maxRecDepth 4096 in
set_option maxHeartbeats 3000000 in
theorem source_exact : renderLines shader = metalLines := by decide +kernel

def render (p : Program) : String := String.intercalate "\n" (renderLines p)

theorem text_exact : render shader = String.intercalate "\n" metalLines :=
  congrArg (String.intercalate "\n") source_exact

end MetalChain
