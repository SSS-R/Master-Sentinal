//! The part of the app that does not need Windows: what a reading looks like,
//! which readings mean trouble, and how to write that down.

pub mod brand;
#[cfg(any(test, feature = "demo"))]
pub mod demo;
pub mod events;
pub mod fmt;
pub mod history;
pub mod lookup;
pub mod model;
pub mod power_report;
pub mod probe;
pub mod redact;
pub mod report;
pub mod rules;
pub mod settings;
pub mod smart;
pub mod smbios;
pub mod stopcodes;
pub mod tools;
