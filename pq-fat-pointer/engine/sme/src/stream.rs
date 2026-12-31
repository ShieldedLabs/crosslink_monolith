//! Batched BLAKE3 for fixed-length WHIR Merkle images on Apple
//! Silicon. Streaming SVE rotates each of sixteen u32 lanes in one XAR.
//! No gathers, cross-lane carries, ZA state, or variable-length blocks.

use std::mem::MaybeUninit;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Write complete groups of 16 independent single-chunk keyed hashes.
/// Return the initialized prefix length. A busy or unsupported machine
/// returns zero so the caller can hash the entire slice using NEON.
pub fn hash_prefix(
    cv: [u32; 8],
    first: bool,
    width: usize,
    rows: &[u8],
    out: &mut [MaybeUninit<[u8; 32]>],
) -> usize {
    static BUSY: AtomicBool = AtomicBool::new(false);
    static LOGGED: OnceLock<()> = OnceLock::new();
    // Amortize the mode switches. Never wait for the streaming unit.
    if rows.len() < 8192 || out.len() < 16 {
        return 0;
    }
    if !super::available() {
        return 0;
    }
    assert!((64..=512).contains(&width) && width.is_multiple_of(64));
    assert_eq!(out.len().checked_mul(width), Some(rows.len()));
    // One streaming worker at a time. The other workers hash with the
    // platform implementation without spinning or blocking.
    if BUSY.compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return 0;
    }
    let groups = out.len() / 16;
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
    // SAFETY: SME2 is available. Each group reads 16 * width bytes and
    // writes 16 * 32 bytes. kernel checks the live SVL before either access.
    let ran = unsafe {
        kernel(
            &init,
            16 | u32::from(first),
            rows.as_ptr(),
            width,
            out.as_mut_ptr(),
            groups,
        )
    };
    BUSY.store(false, Ordering::Relaxed);
    if !ran {
        return 0;
    }
    LOGGED.get_or_init(|| {
        if std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
            eprintln!(
                "blake3 fixed: backend=streaming-sve rows={} width={width}",
                groups * 16
            );
        }
    });
    groups * 16
}

// Add or XOR-rotate four independent streams of BLAKE3 state words.
macro_rules! add4 {
    ([$($d:literal),+], [$($x:literal),+]) => {
        concat!($("add z", $d, ".s, z", $d, ".s, z", $x, ".s\n",)+)
    };
}
macro_rules! xar4 {
    ([$($d:literal),+], [$($x:literal),+], $r:literal) => {
        concat!($("xar z", $d, ".s, z", $d, ".s, z", $x, ".s, #", $r, "\n",)+)
    };
}
macro_rules! mix {
    ($b:tt, $c:tt, $d:tt, $even:tt, $odd:tt) => {
        concat!(
            add4!([0, 1, 2, 3], $b),
            add4!([0, 1, 2, 3], $even),
            xar4!($d, [0, 1, 2, 3], 16),
            add4!($c, $d),
            xar4!($b, $c, 12),
            add4!([0, 1, 2, 3], $b),
            add4!([0, 1, 2, 3], $odd),
            xar4!($d, [0, 1, 2, 3], 8),
            add4!($c, $d),
            xar4!($b, $c, 7),
        )
    };
}
macro_rules! round {
    ($a:literal,$b:literal,$c:literal,$d:literal,$e:literal,$f:literal,$g:literal,$h:literal,
     $i:literal,$j:literal,$k:literal,$l:literal,$m:literal,$n:literal,$o:literal,$p:literal) => {
        concat!(
            mix!(
                [4, 5, 6, 7],
                [8, 9, 10, 11],
                [12, 13, 14, 15],
                [$a, $c, $e, $g],
                [$b, $d, $f, $h]
            ),
            mix!(
                [5, 6, 7, 4],
                [10, 11, 8, 9],
                [15, 12, 13, 14],
                [$i, $k, $m, $o],
                [$j, $l, $n, $p]
            ),
        )
    };
}

// The first output uses a free vector. The other reuses its first input.
macro_rules! zip {
    ($(($to:literal, $a:literal, $b:literal)),+) => {
        concat!($(
            "zip1 z", $to, ".s, z", $a, ".s, z", $b, ".s\n",
            "zip2 z", $a, ".s, z", $a, ".s, z", $b, ".s\n",
        )+)
    };
}
macro_rules! load_rows {
    ($($r:literal),+) => {
        concat!($("ld1w {{z", $r, ".s}}, p0/z, [x11]\nadd x11, x11, {width}\n",)+)
    };
}

// This is a non-streaming ABI leaf. Keep PSTATE.ZA untouched, make no calls
// in streaming mode and declare every vector clobber across both switches.
#[inline(never)]
unsafe fn kernel(
    init: &[u32; 12],
    first_flags: u32,
    rows: *const u8,
    width: usize,
    out: *mut MaybeUninit<[u8; 32]>,
    groups: usize,
) -> bool {
    let svl: usize;
    // SAFETY: the caller checked widths, group count, buffers and feature
    // support. Each iteration loads one 64-byte block of each of 16 rows.
    // The eight output registers contain exactly 16 contiguous digests.
    unsafe {
        core::arch::asm!(
            ".arch_extension sme",
            "rdsvl {svl}, #1",
            "cmp {svl}, #64",
            "b.ne 4f",
            "smstart sm",
            "ptrue p0.s",
            "2:",
            "ld1rw {{z0.s}}, p0/z, [{init}]",
            "ld1rw {{z1.s}}, p0/z, [{init}, #4]",
            "ld1rw {{z2.s}}, p0/z, [{init}, #8]",
            "ld1rw {{z3.s}}, p0/z, [{init}, #12]",
            "ld1rw {{z4.s}}, p0/z, [{init}, #16]",
            "ld1rw {{z5.s}}, p0/z, [{init}, #20]",
            "ld1rw {{z6.s}}, p0/z, [{init}, #24]",
            "ld1rw {{z7.s}}, p0/z, [{init}, #28]",
            "mov x9, {rows}",
            "mov x10, {blocks}",
            "3:",
            // Four ZIP passes transpose sixteen complete input blocks.
            // Input register order leaves message words in z16..z31.
            "mov x11, x9",
            load_rows!(31,15,22,30,21,29,10,14,19,27,9,13,16,20,24,28),
            zip!((23,31,19),(11,15,27),(18,22,9),(26,30,13),(17,21,16),(25,29,20),(8,10,24),(12,14,28)),
            zip!((19,23,17),(27,31,21),(9,11,25),(13,15,29),(16,18,8),(20,22,10),(24,26,12),(28,30,14)),
            zip!((17,19,16),(21,23,18),(25,27,20),(29,31,22),(8,9,24),(10,11,26),(12,13,28),(14,15,30)),
            zip!((16,17,8),(18,19,9),(20,21,10),(22,23,11),(24,25,12),(26,27,13),(28,29,14),(30,31,15)),
            "ld1rw {{z8.s}}, p0/z, [{init}, #32]",
            "ld1rw {{z9.s}}, p0/z, [{init}, #36]",
            "ld1rw {{z10.s}}, p0/z, [{init}, #40]",
            "ld1rw {{z11.s}}, p0/z, [{init}, #44]",
            "mov z12.s, #0",
            "mov z13.s, #0",
            "mov z14.s, #64",
            // KEYED plus optional START on the first block and END|ROOT
            // on the last. Both conditions hold for single-block rows.
            "mov w12, #16",
            "cmp x10, {blocks}",
            "csel w12, {first:w}, w12, eq",
            "add w13, w12, #10",
            "cmp x10, #1",
            "csel w12, w13, w12, eq",
            "mov z15.s, w12",
            round!(16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31),
            round!(18,22,19,26,23,16,20,29,17,27,28,21,25,30,31,24),
            round!(19,20,26,28,29,18,23,30,22,21,25,16,27,31,24,17),
            round!(26,23,28,25,30,19,29,31,20,16,27,18,21,24,17,22),
            round!(28,29,25,27,31,26,30,24,23,18,21,19,16,17,22,20),
            round!(25,30,27,21,24,28,31,17,29,19,16,26,18,22,20,23),
            round!(27,31,21,16,17,25,24,22,30,26,18,28,19,20,23,29),
            "eor z0.d, z0.d, z8.d",
            "eor z1.d, z1.d, z9.d",
            "eor z2.d, z2.d, z10.d",
            "eor z3.d, z3.d, z11.d",
            "eor z4.d, z4.d, z12.d",
            "eor z5.d, z5.d, z13.d",
            "eor z6.d, z6.d, z14.d",
            "eor z7.d, z7.d, z15.d",
            "add x9, x9, #64",
            "subs x10, x10, #1",
            "b.ne 3b",
            // Transpose the eight chaining words back into sixteen rows.
            zip!((8,0,4),(9,1,5),(10,2,6),(11,3,7)),
            zip!((4,8,10),(5,0,2),(6,9,11),(7,1,3)),
            zip!((10,4,6),(2,8,9),(11,5,7),(3,0,1)),
            "st1w {{z10.s}}, p0, [{out}]",
            "st1w {{z4.s}}, p0, [{out}, #1, mul vl]",
            "st1w {{z2.s}}, p0, [{out}, #2, mul vl]",
            "st1w {{z8.s}}, p0, [{out}, #3, mul vl]",
            "st1w {{z11.s}}, p0, [{out}, #4, mul vl]",
            "st1w {{z5.s}}, p0, [{out}, #5, mul vl]",
            "st1w {{z3.s}}, p0, [{out}, #6, mul vl]",
            "st1w {{z0.s}}, p0, [{out}, #7, mul vl]",
            "add {rows}, {rows}, {width}, lsl #4",
            "add {out}, {out}, #512",
            "subs {groups}, {groups}, #1",
            "b.ne 2b",
            "smstop sm",
            "4:",
            svl = out(reg) svl,
            init = in(reg) init.as_ptr(),
            first = in(reg) first_flags,
            rows = inout(reg) rows => _,
            out = inout(reg) out => _,
            width = in(reg) width,
            blocks = in(reg) width / 64,
            groups = inout(reg) groups => _,
            out("x9") _, out("x10") _, out("x11") _, out("x12") _, out("x13") _,
            out("p0") _, out("p1") _, out("p2") _, out("p3") _,
            out("p4") _, out("p5") _, out("p6") _, out("p7") _,
            out("p8") _, out("p9") _, out("p10") _, out("p11") _,
            out("p12") _, out("p13") _, out("p14") _, out("p15") _,
            out("ffr") _,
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
    svl == 64
}
