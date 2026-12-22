//! Four independent fixed-image BLAKE3 hashes on Apple NEON with SHA3.
//! Used on ordinary cores when streaming SVE is busy or unavailable.
use std::mem::MaybeUninit;

/// Hash the complete four-row prefix. The caller handles remaining rows.
pub fn hash_prefix(
    cv: [u32; 8],
    first: bool,
    width: usize,
    rows: &[u8],
    out: &mut [MaybeUninit<[u8; 32]>],
) -> usize {
    if out.len() < 4 || !std::arch::is_aarch64_feature_detected!("sha3") {
        return 0;
    }
    assert!((64..=512).contains(&width) && width.is_multiple_of(64));
    assert_eq!(out.len().checked_mul(width), Some(rows.len()));
    let groups = out.len() / 4;
    let init = [
        cv[0],
        cv[1],
        cv[2],
        cv[3],
        cv[4],
        cv[5],
        cv[6],
        cv[7],
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
    ];
    // SAFETY: SHA3 is available. Each group reads exactly 4 * width bytes
    // of whole blocks and writes exactly 4 * 32 bytes in its own output.
    unsafe {
        kernel(
            &init,
            16 | u32::from(first),
            rows.as_ptr(),
            width,
            out.as_mut_ptr(),
            groups,
        );
    }
    static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    LOGGED.get_or_init(|| {
        if std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
            eprintln!(
                "blake3 fixed: backend=neon-xar rows={} width={width}",
                groups * 4
            );
        }
    });
    4 * groups
}

// One vector per state word v0..v15. The last two message vectors go
// to scratch so v30 can hold the ROR8 mask and v31 can serve as a temporary.
macro_rules! message {
    ($a:tt, 30) => {
        concat!("ldr q31, [{scratch}]\n", message!($a, tmp))
    };
    ($a:tt, 31) => {
        concat!("ldr q31, [{scratch}, #16]\n", message!($a, tmp))
    };
    ($a:tt, tmp) => {
        concat!("add v", $a, ".4s, v", $a, ".4s, v31.4s\n")
    };
    ($a:tt, $m:tt) => {
        concat!("add v", $a, ".4s, v", $a, ".4s, v", $m, ".4s\n")
    };
}

// Compute ROR32(B XOR C, k). XAR rotates the XOR in pairs of 32-bit
// lanes, so only the low 32-k bits are correct. EOR in parallel supplies
// the original lane's low k bits and SLI inserts those at the high end.
#[rustfmt::skip]
macro_rules! rotate_b {
    ($b:tt, $c:tt, $k:tt, $other:tt) => {
        concat!(
            "eor v31.16b, v", $b, ".16b, v", $c, ".16b\n",
            "xar v", $b, ".2d, v", $b, ".2d, v", $c, ".2d, #", $k, "\n",
            "sli v", $b, ".4s, v31.4s, #", $other, "\n",
        )
    };
}

// Execute four G functions in parallel across each row. Add message
// words as early as allowed by the previous read of A.
macro_rules! mix {
    ($(($a:tt, $b:tt, $c:tt, $d:tt, $even:tt, $odd:tt)),+) => {
        concat!(
            $(message!($a, $even),)+
            $("add v", $a, ".4s, v", $a, ".4s, v", $b, ".4s\n",)+
            $("eor v", $d, ".16b, v", $d, ".16b, v", $a, ".16b\n",)+
            $("rev32 v", $d, ".8h, v", $d, ".8h\n",)+
            $(message!($a, $odd),)+
            $("add v", $c, ".4s, v", $c, ".4s, v", $d, ".4s\n",)+
            $(rotate_b!($b, $c, 12, 20),)+
            $("add v", $a, ".4s, v", $a, ".4s, v", $b, ".4s\n",)+
            $("eor v", $d, ".16b, v", $d, ".16b, v", $a, ".16b\n",)+
            $("tbl v", $d, ".16b, {{v", $d, ".16b}}, v30.16b\n",)+
            $("add v", $c, ".4s, v", $c, ".4s, v", $d, ".4s\n",)+
            $(rotate_b!($b, $c, 7, 25),)+
        )
    };
}

macro_rules! round {
    ($a:tt,$b:tt,$c:tt,$d:tt,$e:tt,$f:tt,$g:tt,$h:tt,
     $i:tt,$j:tt,$k:tt,$l:tt,$m:tt,$n:tt,$o:tt,$p:tt) => {
        concat!(
            mix!(
                (0, 4, 8, 12, $a, $b),
                (1, 5, 9, 13, $c, $d),
                (2, 6, 10, 14, $e, $f),
                (3, 7, 11, 15, $g, $h)
            ),
            mix!(
                (0, 5, 10, 15, $i, $j),
                (1, 6, 11, 12, $k, $l),
                (2, 7, 8, 13, $m, $n),
                (3, 4, 9, 14, $o, $p)
            ),
        )
    };
}

// Transpose a four-row, four-word square in place using v8..v11.
macro_rules! transpose {
    ($a:tt, $b:tt, $c:tt, $d:tt) => {
        concat!(
            "trn1 v8.4s, v",
            $a,
            ".4s, v",
            $b,
            ".4s\n",
            "trn2 v9.4s, v",
            $a,
            ".4s, v",
            $b,
            ".4s\n",
            "trn1 v10.4s, v",
            $c,
            ".4s, v",
            $d,
            ".4s\n",
            "trn2 v11.4s, v",
            $c,
            ".4s, v",
            $d,
            ".4s\n",
            "zip1 v",
            $a,
            ".2d, v8.2d, v10.2d\n",
            "zip1 v",
            $b,
            ".2d, v9.2d, v11.2d\n",
            "zip2 v",
            $c,
            ".2d, v8.2d, v10.2d\n",
            "zip2 v",
            $d,
            ".2d, v9.2d, v11.2d\n",
        )
    };
}

#[target_feature(enable = "sha3")]
#[inline(never)]
unsafe fn kernel(
    init: &[u32; 12],
    first_flags: u32,
    rows: *const u8,
    width: usize,
    out: *mut MaybeUninit<[u8; 32]>,
    groups: usize,
) {
    const ROTATE: [u8; 16] = [1, 2, 3, 0, 5, 6, 7, 4, 9, 10, 11, 8, 13, 14, 15, 12];
    let mut scratch = MaybeUninit::<[u8; 32]>::uninit();
    // SAFETY: hash_prefix checks width, lengths, positive group count
    // and SHA3. Each postincrement consumes 32 bytes of one row or writes
    // one digest. The only temporary memory is initialized by STP before
    // LDR reads it. No calls or stack pointer changes occur here.
    unsafe {
        core::arch::asm!(
            "2:",
            "mov x9, {rows}",
            "add x10, x9, {width}",
            "add x11, x10, {width}",
            "add x12, x11, {width}",
            "mov x13, {blocks}",
            "mov x15, {init}",
            "ld1r {{v0.4s}}, [x15], #4",
            "ld1r {{v1.4s}}, [x15], #4",
            "ld1r {{v2.4s}}, [x15], #4",
            "ld1r {{v3.4s}}, [x15], #4",
            "ld1r {{v4.4s}}, [x15], #4",
            "ld1r {{v5.4s}}, [x15], #4",
            "ld1r {{v6.4s}}, [x15], #4",
            "ld1r {{v7.4s}}, [x15], #4",
            "3:",
            "ldp q16, q20, [x9], #32",
            "ldp q17, q21, [x10], #32",
            "ldp q18, q22, [x11], #32",
            "ldp q19, q23, [x12], #32",
            "ldp q24, q28, [x9], #32",
            "ldp q25, q29, [x10], #32",
            "ldp q26, q30, [x11], #32",
            "ldp q27, q31, [x12], #32",
            transpose!(16,17,18,19),
            transpose!(20,21,22,23),
            transpose!(24,25,26,27),
            transpose!(28,29,30,31),
            "stp q30, q31, [{scratch}]",
            "ldr q30, [{rotate}]",
            "add x15, {init}, #32",
            "ld1r {{v8.4s}}, [x15], #4",
            "ld1r {{v9.4s}}, [x15], #4",
            "ld1r {{v10.4s}}, [x15], #4",
            "ld1r {{v11.4s}}, [x15], #4",
            "movi v12.4s, #0",
            "movi v13.4s, #0",
            "movi v14.4s, #64",
            "mov w14, #16",
            "cmp x13, {blocks}",
            "csel w14, {first:w}, w14, eq",
            "add w15, w14, #10",
            "cmp x13, #1",
            "csel w14, w15, w14, eq",
            "dup v15.4s, w14",
            round!(16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31),
            round!(18,22,19,26,23,16,20,29,17,27,28,21,25,30,31,24),
            round!(19,20,26,28,29,18,23,30,22,21,25,16,27,31,24,17),
            round!(26,23,28,25,30,19,29,31,20,16,27,18,21,24,17,22),
            round!(28,29,25,27,31,26,30,24,23,18,21,19,16,17,22,20),
            round!(25,30,27,21,24,28,31,17,29,19,16,26,18,22,20,23),
            round!(27,31,21,16,17,25,24,22,30,26,18,28,19,20,23,29),
            "eor v0.16b, v0.16b, v8.16b",
            "eor v1.16b, v1.16b, v9.16b",
            "eor v2.16b, v2.16b, v10.16b",
            "eor v3.16b, v3.16b, v11.16b",
            "eor v4.16b, v4.16b, v12.16b",
            "eor v5.16b, v5.16b, v13.16b",
            "eor v6.16b, v6.16b, v14.16b",
            "eor v7.16b, v7.16b, v15.16b",
            "subs x13, x13, #1",
            "b.ne 3b",
            transpose!(0,1,2,3),
            transpose!(4,5,6,7),
            "stp q0, q4, [{out}], #32",
            "stp q1, q5, [{out}], #32",
            "stp q2, q6, [{out}], #32",
            "stp q3, q7, [{out}], #32",
            "add {rows}, {rows}, {width}, lsl #2",
            "subs {groups}, {groups}, #1",
            "b.ne 2b",
            init = in(reg) init.as_ptr(),
            first = in(reg) first_flags,
            rows = inout(reg) rows => _,
            out = inout(reg) out => _,
            width = in(reg) width,
            blocks = in(reg) width / 64,
            groups = inout(reg) groups => _,
            rotate = in(reg) ROTATE.as_ptr(),
            scratch = in(reg) scratch.as_mut_ptr(),
            out("x9") _, out("x10") _, out("x11") _, out("x12") _,
            out("x13") _, out("x14") _, out("x15") _,
            out("v0") _, out("v1") _, out("v2") _, out("v3") _,
            out("v4") _, out("v5") _, out("v6") _, out("v7") _,
            out("v8") _, out("v9") _, out("v10") _, out("v11") _,
            out("v12") _, out("v13") _, out("v14") _, out("v15") _,
            out("v16") _, out("v17") _, out("v18") _, out("v19") _,
            out("v20") _, out("v21") _, out("v22") _, out("v23") _,
            out("v24") _, out("v25") _, out("v26") _, out("v27") _,
            out("v28") _, out("v29") _, out("v30") _, out("v31") _,
            options(nostack)
        );
    }
}
