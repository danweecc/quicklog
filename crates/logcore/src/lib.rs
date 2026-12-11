//! Core logbook library: QSO model, SQLite store, ADIF, country resolution
//! and the in-memory worked-before index. No UI, no network.

pub mod adif;
pub mod band;
pub mod country;
pub mod grid;
pub mod model;
pub mod store;
pub mod worked;

pub use model::{Confirmation, Qso, Reference};
pub use store::Store;
