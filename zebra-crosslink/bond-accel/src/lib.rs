//! Models of the state behind bond rewards and finalizer voting power, for surveying
//! acceleration structures (crosslink_monolith#172). Not consensus code: nothing in the node
//! depends on this crate.
//!
//! Every model implements [`Model`] over the same [`workload`] stream. [`reference`] is a
//! high-precision model used as the ideal; [`runner`] runs models beside it and measures error,
//! conservation and work. `tests/real_code.rs` checks [`eager`] against the node's own payout
//! function, so the baseline is the real rule and not a reading of it.
//!
//! The assumptions a model relies on are unit constants in [`assumptions`], named at each site
//! that relies on them with `let () = ASSUME_…;`.

pub mod assumptions;
pub mod decisions;
pub mod eager;
pub mod f1;
pub mod fast_reference;
pub mod hybrid;
pub mod index;
pub mod kinetic;
pub mod lifecycle;
pub mod model;
pub mod policy;
pub mod reference;
pub mod runner;
pub mod share_pool;
pub mod slash_index;
pub mod units;
pub mod wide;
pub mod workload;

pub use model::{BondId, FinId, Model};
pub use policy::{Absence, BankEarns, Commission, Dust, Participation, Policy};
