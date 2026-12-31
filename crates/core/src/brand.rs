//! The product's name and addresses, in one place.
//!
//! Renaming the product means changing this file, the exe's name in
//! `crates/app/Cargo.toml`, its version details in `crates/app/build.rs`, and
//! the README.

pub const PRODUCT: &str = "Master Sentinal";
pub const TAGLINE: &str = "Find out what is wrong with your PC";
/// Folder under `%APPDATA%`. The Python releases used the same folder, so
/// health history carries over.
pub const DATA_DIR: &str = "MasterSentinal";
pub const REPO_URL: &str = "https://github.com/SSS-R/Master-Sentinal";
pub const RELEASES_URL: &str = "https://github.com/SSS-R/Master-Sentinal/releases";
pub const ISSUES_URL: &str = "https://github.com/SSS-R/Master-Sentinal/issues";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
