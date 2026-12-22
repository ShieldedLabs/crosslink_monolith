//! Proofs that stand in for the signatures of trailing finality certificates, and a toy A/B around
//! them: a node that keeps every certificate's signatures (control) against one that replaces them
//! with recursive proofs of quorum, one for each certificate tree (recursive). `README.md` says what
//! is modelled and what is left out.

pub mod cert;
pub mod chain;
pub mod circuit;
pub mod hash;
pub mod lms;
pub mod node;
pub mod tree;
pub mod world;
