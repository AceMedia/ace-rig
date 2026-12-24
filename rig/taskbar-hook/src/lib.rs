//! The part of Ace Rig that works inside Explorer: what both sides share (`geom`, `proto`)
//! and Ace Rig's side (`guard`, `control`). The library itself is in `dll/`.
//!
//! `control::Target` decides what is touched. Tests use a stand-in taskbar (`host/`); the
//! real one needs `control::LiveConsent`.
#![cfg(windows)]

pub mod control;
pub mod geom;
pub mod guard;
pub mod proto;
pub mod sizes;
