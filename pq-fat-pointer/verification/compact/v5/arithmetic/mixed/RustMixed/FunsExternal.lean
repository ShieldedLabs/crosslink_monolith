module
public import RustMixed.Types
@[expose] public section
open Aeneas Aeneas.Std Result
namespace RustMixed
set_option linter.style.nameCheck false
noncomputable abbrev core.core_arch.x86.__m128i.Insts.CoreCloneClone.clone :=
  RustXmm.core.core_arch.x86.__m128i.Insts.CoreCloneClone.clone
noncomputable abbrev core.core_arch.x86.pclmulqdq._mm_clmulepi64_si128 :=
  RustXmm.core.core_arch.x86.pclmulqdq._mm_clmulepi64_si128
def core.core_arch.x86_64.sse2._mm_cvtsi64_si128 (a : I64) : Result RustXmm.W :=
  ok (RustXmm.pair64 ⟨a.bv⟩ 0#u64)
noncomputable abbrev core.mem.size_of := RustXmm.core.mem.size_of
noncomputable abbrev core.mem.transmute_copy {Src : Type} (Dst : Type) (v : Src) :=
  RustXmm.core.mem.transmute_copy Dst v
end RustMixed
