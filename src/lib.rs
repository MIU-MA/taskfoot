extern crate self as taskfoot;

mod audit;
mod baseline;
mod cli;
mod command;
mod connect;
mod git_check;
mod hooks;
mod ledger;
mod locations;
mod offline;
mod operations;
mod report;
mod store;
mod timeline;
mod trace;

pub use command::dispatch;
use command::failure;
pub mod contracts;
pub mod desktop;
pub mod disk;
pub mod memory;
pub mod runner;
