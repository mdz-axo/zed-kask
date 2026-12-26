#![cfg_attr(not(test), forbid(unsafe_code))]
#![warn(clippy::let_underscore_future)]
//! hKask Keystore — OS keychain access and passphrase provisioning.
//!
//! All keychain reads/writes go through `oo7::Keyring` directly.
//! URL operations offer sync wrappers and dedicated-Tokio-runtime-backed async methods;
//! key-based operations remain synchronous. Data-service and passphrase
//! entries use `kask://credentials/<key>`; inference-provider entries use
//! their provider API URL. Both use zed's `LinuxPlatform::write_credentials`
//! attribute schema in the same OS keychain.
//!
//! The MCP servers' `resolve_credential` reads API keys from env vars only
//! (injected by `build_mcp_server_env`, which reads the canonical keychain URLs).
//! The DB passphrase is read by this crate via `resolve_db_passphrase_string`,
//! which also hits `kask://credentials/*`. There is ONE passphrase for all
//! SQLCipher databases.
//!
//! **Reference model:** SQLCipher (Zetetic), held in `zk-ref-open` as
//! `sqlcipher-carrier-repo-readme.md`, for passphrase-based database
//! encryption; OS keychain access is via `oo7`.

pub mod keychain;
pub mod keychain_keys;
pub mod passphrase;

pub use keychain::{
    KEYCHAIN_QUEUE_CAPACITY, Keychain, KeychainError, KeychainError as KeystoreError,
    provision_db_passphrase_string, resolve, resolve_db_passphrase_string,
};
pub use passphrase::{PassphraseError, generate_passphrase};
