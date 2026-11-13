//! The contract every module shares: the canonical document (`instaconvert/doc@1`),
//! the `Engine` / `Check` / `Exporter` traits and their self-registration slices.
//!
//! Owner: integrator. Changes are additive only (new optional fields with
//! `#[serde(default)]`); a breaking change needs `instaconvert/doc@2` plus a migration test.

pub mod build;
mod decide;
mod doc;
mod money;
pub mod owner_eval;
mod registry;
mod summary;
pub mod walk;

pub use decide::{Decision, DecisionError, apply_decision, user_edit};
pub use doc::*;
pub use money::{Money, MoneyError};
pub use registry::*;
pub use summary::{newest_first, printed_total_diff, recompute_summary, role_key, side_total_diffs, status_key, table_diff};

/// The product's marketing name. The ONLY place it lives in Rust code
/// (the UI reads it from `/api/app/info`). Technical names (repo `instaconvert`,
/// `instaconvert.exe`, data folder `InstaConvert`) are frozen and never follow it.
pub const APP_NAME: &str = "InstaConvert";

/// Schema id written into every canonical document.
pub const SCHEMA: &str = "instaconvert/doc@1";
