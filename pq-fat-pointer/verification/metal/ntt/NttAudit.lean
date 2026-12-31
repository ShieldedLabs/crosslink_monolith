import NttField
import NttComm
import NttSchedule
import NttPass
import NttGrid
import NttTwiddle
import NttTranspose
import NttCompose
import SumcheckIndex

/-! Prints each headline statement and the axioms it depends on. -/

open MetalNtt MetalSumcheck

set_option pp.proofs false

#check @tableMul_eq
#print axioms tableMul_eq
#check @mul_eq_ref
#print axioms mul_eq_ref
#check @tableMul_ref
#print axioms tableMul_ref
#check @bf8_layers
#print axioms bf8_layers
#check @bf4_layers
#print axioms bf4_layers
#check @bf2_layers
#print axioms bf2_layers
#check @refLayer_rows
#print axioms refLayer_rows
#check @pass3_eq
#print axioms pass3_eq
#check @pass2_eq
#print axioms pass2_eq
#check @pass1_eq
#print axioms pass1_eq
#check @word_eq
#print axioms word_eq
#check @word_lt
#print axioms word_lt
#check @word_inj
#print axioms word_inj
#check @word_surj
#print axioms word_surj
#check @no_wrap
#print axioms no_wrap
#check @start32_exact
#print axioms start32_exact
#check @rows_chain
#print axioms rows_chain
#check @rows_end
#print axioms rows_end
#check @rows_disjoint
#print axioms rows_disjoint
#check @twiddle_reads
#print axioms twiddle_reads
#check @plan_layers
#print axioms plan_layers
#check @gpu_eq_ref
#print axioms gpu_eq_ref
#check @run_eq
#print axioms run_eq
#check @blit_ranges
#print axioms blit_ranges
#check @strided
#print axioms strided
#check @tile_slot
#print axioms tile_slot
#check @out_value
#print axioms out_value
#check @out_index
#print axioms out_index
#check @out_cover
#print axioms out_cover
#check @msg_read
#print axioms msg_read
#check @dense_lt
#print axioms dense_lt
#check @dense_inj
#print axioms dense_inj
#check @dense_surj
#print axioms dense_surj
#check @dense_reads
#print axioms dense_reads
#check @per_lane
#print axioms per_lane
#check @eight_words_miss_tail
#print axioms eight_words_miss_tail
#check @nine_words_cover
#print axioms nine_words_cover
#check @partial_bounds
#print axioms partial_bounds
