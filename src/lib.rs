//! Native, read-only terminal client for Aftermath Perpetuals V2.

pub mod account;
pub mod app;
pub mod bigint;
pub mod candle;
pub mod client;
pub mod config;
pub mod error;
pub mod market;
pub mod orderbook;
pub mod state;
pub mod tls;
pub mod ui;
pub mod ws;

pub use app::run;
