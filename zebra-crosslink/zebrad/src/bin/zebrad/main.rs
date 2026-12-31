//! Main entry point for Zebrad

use zebrad::application::{boot, APPLICATION};

// Memory profiling
// #[cfg(not(target_env = "msvc"))]
// #[global_allocator]
// static ALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;
// 
// // #[global_allocator]
// // static ALLOC: std::alloc::System = std::alloc::System;


// Nothing calls into it: linking it is the point. cosmo-build's linker shim
// passes `--wrap` for the libc entry points std uses, and cosmo-compat is what
// defines the matching `__wrap_*`. Without this the rlib is never referenced and
// the link fails on undefined `__wrap_mmap` and friends.
#[cfg(cosmo)]
extern crate cosmo_compat as _;

/// libc symbols the cosmo link asks for and cosmopolitan does not provide.
#[cfg(cosmo)]
#[allow(unsafe_code)]
mod cosmo_missing {
    /// tokio's signal registry sizes its table with libc::SIGRTMAX(), which on
    /// target_os = "linux" is a call to glibc's `__libc_current_sigrtmax`.
    /// Linux's value; the table only has to cover the signals tokio is asked for.
    #[unsafe(no_mangle)]
    extern "C" fn __libc_current_sigrtmax() -> std::ffi::c_int {
        64
    }

    /// rocksdb's trace replayer calls `std::llround`; cosmopolitan's libm has
    /// `lround` and `round` but not the `long long` one. Both round half away
    /// from zero, as `f64::round` does; out of range is unspecified in C.
    #[unsafe(no_mangle)]
    extern "C" fn llround(x: f64) -> std::ffi::c_longlong {
        x.round() as std::ffi::c_longlong
    }
}

/// Ends the process if this CPU, or the system it runs under, lacks an instruction set this build
/// uses throughout.
///
/// It asks the CPU itself: `is_x86_feature_detected!` answers yes to whatever the build turns on.
/// It works on integers and calls only what the standard library ships compiled, so that a missing
/// instruction does not stop it first.
#[cfg(target_arch = "x86_64")]
#[inline(never)]
#[allow(unsafe_code, unused_unsafe)]
fn require_cpu_features() {
    use std::arch::x86_64::{__cpuid, __cpuid_count, _xgetbv};
    use std::io::Write;

    // SAFETY: every x86-64 CPU has `cpuid`, and each leaf is read only if the CPU has it.
    // `xgetbv` is there when the system has turned on XSAVE, which bit 27 says.
    let (ecx1, ebx7, ecx7, ecx81, avx_state) = unsafe {
        let ecx1 = __cpuid(1).ecx;
        let (ebx7, ecx7) = if __cpuid(0).eax >= 7 { let leaf = __cpuid_count(7, 0); (leaf.ebx, leaf.ecx) } else { (0, 0) };
        let ecx81 = if __cpuid(0x8000_0000).eax >= 0x8000_0001 { __cpuid(0x8000_0001).ecx } else { 0 };
        (ecx1, ebx7, ecx7, ecx81, ecx1 & (1 << 27) != 0 && _xgetbv(0) & 6 == 6)
    };

    let mut missing = false;
    let mut require = |built_in: bool, present: bool, name: &str| {
        if built_in && !present {
            let lead = if missing { ", " } else { "zebrad cannot run here: this CPU or its virtual machine lacks " };
            let _ = std::io::stderr().write_all(lead.as_bytes());
            let _ = std::io::stderr().write_all(name.as_bytes());
            missing = true;
        }
    };
    require(cfg!(target_feature = "ssse3"), ecx1 & (1 << 9) != 0, "SSSE3");
    require(cfg!(target_feature = "sse4.1"), ecx1 & (1 << 19) != 0, "SSE4.1");
    require(cfg!(target_feature = "sse4.2"), ecx1 & (1 << 20) != 0, "SSE4.2");
    require(cfg!(target_feature = "popcnt"), ecx1 & (1 << 23) != 0, "POPCNT");
    require(cfg!(target_feature = "movbe"), ecx1 & (1 << 22) != 0, "MOVBE");
    require(cfg!(target_feature = "pclmulqdq"), ecx1 & (1 << 1) != 0, "PCLMULQDQ");
    require(cfg!(target_feature = "aes"), ecx1 & (1 << 25) != 0, "AES");
    require(cfg!(target_feature = "avx"), ecx1 & (1 << 28) != 0 && avx_state, "AVX");
    require(cfg!(target_feature = "f16c"), ecx1 & (1 << 29) != 0, "F16C");
    require(cfg!(target_feature = "fma"), ecx1 & (1 << 12) != 0, "FMA");
    require(cfg!(target_feature = "avx2"), ebx7 & (1 << 5) != 0, "AVX2");
    require(cfg!(target_feature = "bmi1"), ebx7 & (1 << 3) != 0, "BMI1");
    require(cfg!(target_feature = "bmi2"), ebx7 & (1 << 8) != 0, "BMI2");
    require(cfg!(target_feature = "lzcnt"), ecx81 & (1 << 5) != 0, "LZCNT");
    require(cfg!(target_feature = "gfni"), ecx7 & (1 << 8) != 0, "GFNI");
    require(cfg!(target_feature = "vpclmulqdq"), ecx7 & (1 << 10) != 0 && avx_state, "VPCLMULQDQ");
    if missing {
        let _ = std::io::stderr().write_all(b"\n");
        std::process::exit(1);
    }
}

/// Process entry point for `zebrad`
fn main() {
    #[cfg(target_arch = "x86_64")]
    require_cpu_features();
    run();
}

// Apart from `main`, whose first instructions run before the CPU is checked.
#[inline(never)]
fn run() {
    // Before anything that could write to stdout, which carries the replies.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == zebra_state::new_network::proof_program::SUBCOMMAND) {
        std::process::exit(zebrad::certificate_proofs::run());
    }

    #[cfg(cosmo)]
    if let Err(error) = zebrad::components::tokio::install_portable_signal_handlers() {
        let _ = zebra_logging::write_diagnostic(
            std::io::stderr(),
            tracing::Level::ERROR,
            "node.signal_setup_failed",
            &error.to_string(),
        );
        std::process::exit(1);
    }

    // Enable backtraces by default for zebrad, but allow users to override it.
    if std::env::var_os("RUST_BACKTRACE").is_none() {
        std::env::set_var("RUST_BACKTRACE", "1");
        // Disable library backtraces (i.e. eyre) to avoid performance hit for
        // non-panic errors, but allow users to override it.
        if std::env::var_os("RUST_LIB_BACKTRACE").is_none() {
            std::env::set_var("RUST_LIB_BACKTRACE", "0");
        }
    }
    boot(&APPLICATION);
}
