//! The standard library's `cfg_select!`, which is stable from Rust 1.95.
#![no_std]

/// Compile the first arm whose `cfg` holds. It expands to items or to a block's statements: where an
/// expression is wanted, put it alone in a block.
#[macro_export]
macro_rules! cfg_select {
    (_ => { $($output:tt)* } $(,)?) => { $($output)* };
    (_ => $output:expr $(,)?) => { $output };
    ($cfg:meta => { $($output:tt)* } $(,)? $($rest:tt)*) => {
        #[cfg($cfg)]
        $crate::cfg_select! { _ => { $($output)* } }
        #[cfg(not($cfg))]
        $crate::cfg_select! { $($rest)* }
    };
    ($cfg:meta => $output:expr, $($rest:tt)*) => {
        #[cfg($cfg)]
        $crate::cfg_select! { _ => $output }
        #[cfg(not($cfg))]
        $crate::cfg_select! { $($rest)* }
    };
}
