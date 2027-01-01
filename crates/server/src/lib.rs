//! Runs Butler's agents on a computer of your own, for apps that connect to
//! it. The apps show the work; the server does it and keeps every step.

mod connection;
pub mod hub;
pub mod listen;
pub mod store;
pub mod terminals;

pub use axum::serve;
pub use connection::router;
pub use hub::Hub;
pub use store::{Store, StoreError};
