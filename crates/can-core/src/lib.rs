//! Core library for the Rust SavvyCAN work-alike:
//! CAN frame type, GVRET serial/TCP protocol codec and log file formats.
//!
//! This crate has no GUI or I/O-thread dependencies so it can be tested in isolation.

pub mod frame;
pub mod gvret;
pub mod log;
