//! The existing mobile Noise wire protocol shared with the desktop gateway.
//! Account, process and permission admission belong to the caller.
mod control;
pub mod origin;
pub use control::*;
