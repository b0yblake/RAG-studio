//! `rag-bridge`: the device side of L05 (ADR 0007). It pairs machine B with
//! one Hub project and channel, keeps the binding's read-only credential
//! with DPAPI under the current Windows account, and reads status, search
//! results and chunks over the Hub's REST API. It never holds a person's
//! password or Web cookie.

pub mod cli;
pub mod connect;
pub mod http;
pub mod hub;
pub mod secrets;
pub mod store;
