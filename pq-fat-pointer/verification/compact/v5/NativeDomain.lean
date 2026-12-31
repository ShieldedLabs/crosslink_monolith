module
public import NativeXof

@[expose] public section
namespace Compact.Portable.TapeSponge
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol
set_option maxHeartbeats 1000000

theorem v5_iv : RustRoster.v5_initial_domain ⦃ iv => rootBytes iv = Hash.domain marker ⦄ := by
  unfold RustRoster.v5_initial_domain
  step as ⟨s,put,source,rebuild⟩
  step as ⟨head,tail,join,hlen,tlen,left,right,joined⟩
  simp only [lift,bind_ok]
  let pre := (Array.make 26#usize [
        67#u8, 114#u8, 111#u8, 115#u8, 115#u8, 108#u8, 105#u8, 110#u8, 107#u8,
        32#u8, 102#u8, 108#u8, 97#u8, 116#u8, 32#u8, 87#u8, 72#u8, 73#u8,
        82#u8, 32#u8, 66#u8, 76#u8, 65#u8, 75#u8, 69#u8, 51#u8]).to_slice
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 head pre (by simp [pre,hlen]))
  intro head' copied
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 tail
    RustRoster.V5_MARKER.to_slice (by scalar_tac))
  intro tail' copied'
  let tag := (Array.make 19#usize [
        67#u8, 114#u8, 111#u8, 115#u8, 115#u8, 108#u8, 105#u8, 110#u8, 107#u8,
        47#u8, 118#u8, 51#u8, 47#u8, 100#u8, 111#u8, 109#u8, 97#u8, 105#u8, 110#u8]).to_slice
  have domain : bytes tag = label "domain" := by
    simp [tag,bytes,Array.val_to_slice,Aeneas.Std.Array.make,Array.from_val,label]
    decide +kernel
  let input := (put (join (head',tail'))).to_slice
  have size : input.val.length ≤ 1024 := by simp [input]
  have st := joined head' tail' (by rw [copied]; simp [pre]) (by rw [copied']; scalar_tac)
  have full : (join (head',tail')).val.length = (34#usize).val := by scalar_tac
  have exactBytes : bytes input = Hash.domainInput marker := by
    unfold input bytes
    rw [Array.val_to_slice,rebuild,Array.from_slice_val _ _ full,st.1,copied,copied']
    simp [List.map_append,Hash.domainInput,marker,enabledProfile,Profile.tag,pre,
      RustRoster.V5_MARKER,Aeneas.Std.Array.make,Array.from_val]
    decide +kernel
  apply spec_bind (domain_exact "domain" tag input domain (by decide +kernel) size)
  rintro _ ⟨a,b,rfl,ha,_⟩
  simp [spec_ok,ha,exactBytes,Hash.domain]

end Compact.Portable.TapeSponge
