#![doc = include_str!("../README.md")]

pub use backend::{Backend, BackendError, BackendRead, BackendWrite, Change, Changes};
pub use encrypted::KeystoreError;
pub use error::StoreError;
pub use key::Key;
pub use store::{ReadTx, Store, WriteTx};

pub mod backend;
mod encrypted;
mod error;
mod key;
mod store;
#[cfg(test)]
mod test_backend;
