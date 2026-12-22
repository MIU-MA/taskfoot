extern crate self as taskfoot;

#[cfg(windows)]
mod audit;
#[cfg(windows)]
mod baseline;
#[cfg(windows)]
mod cli;
#[cfg(windows)]
mod command;
#[cfg(windows)]
mod connect;
#[cfg(windows)]
mod git_check;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod hooks;
#[cfg(windows)]
mod ledger;
#[cfg(windows)]
mod locations;
#[cfg(windows)]
mod offline;
#[cfg(windows)]
mod operations;
#[cfg(windows)]
mod report;
#[cfg(windows)]
pub mod space;
#[cfg(windows)]
mod store;
#[cfg(windows)]
mod timeline;
#[cfg(windows)]
mod trace;
#[cfg(windows)]
mod worktrees;

#[cfg(windows)]
pub use command::dispatch;
#[cfg(windows)]
use command::failure;
pub mod contracts;
#[cfg(windows)]
pub mod desktop;
#[cfg(windows)]
pub mod disk;
#[cfg(windows)]
pub mod memory;
#[cfg(windows)]
pub mod runner;
