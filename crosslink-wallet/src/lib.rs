//! The Crosslink wallet: its engine and its GUI.
//!
//! [`wallet`] holds keys, scanning, sending and staking, plus what the crosslink-wallet program
//! adds around them: the STP link to a node, the config file and the headless JSON-RPC.
//! [`gui`] is the interface that draws a wallet and a live view of the chain.

pub mod wallet;
pub mod gui;
