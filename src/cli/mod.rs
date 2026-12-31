pub mod admin;
mod client;
pub mod control;
pub mod device;
pub mod lan;
mod pairing;
pub mod remote;
#[cfg(any(target_os = "linux", all(test, unix)))]
pub mod service;
pub mod uninstall;
pub mod update;

pub use client::Local;
