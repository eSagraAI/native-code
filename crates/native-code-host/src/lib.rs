//! Native Code Host: the part of Native Code that lives on another computer.
//! It owns the sessions and Bots that run there and answers paired desktops
//! over loopback. macOS, Linux and Windows differ only in `service`,
//! `machine` and `windows`.
pub mod attachments;
pub mod cli;
pub mod command;
mod desktop;
pub mod engine;
pub mod home;
pub mod http;
pub mod log;
pub mod machine;
pub mod policy;
pub mod proxy;
pub mod relay;
pub mod rpc;
pub mod service;
pub mod store;
pub mod tools;
pub mod transfer;
pub mod turn;
#[cfg(windows)]
mod windows;
pub mod workspace;
