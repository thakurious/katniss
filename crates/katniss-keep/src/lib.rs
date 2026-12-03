//! The secrets keeper (D83). Logins live in one file, encrypted with XChaCha20-Poly1305; its key lives in the keyring
//! (or, in tests, in a file). A value is decrypted only to be delivered (the clipboard, a typed field, a file, the voice)
//! and nothing here prints or logs one: [`Entry::public`] is what anything that reaches a model may see. The browser import
//! is [`chrome`]; finding by the words of a site is [`Vault::find`].

pub mod chrome;
mod store;

pub use store::{
    host_of, write_private, Entry, Error, FileKey, Keep, KeyStore, Keyring, Outcome, Result, Vault,
};
