//! Platform services. Frozen names come from `model::ids`.
//!
//! | module | what |
//! |---|---|
//! | `data` | data folder (`%LOCALAPPDATA%\InstaConvert`, package LocalCache when packaged) |
//! | `single_instance`, `pipe`, `queue` | one window; later launches send files over a current-user pipe |
//! | `sandbox`, `job` | the worker: AppContainer (no capabilities) + Job object |
//! | `store` | MSIX/Store mode (package identity, StartupTask) |
//! | `signed`, `fetch`, `models`, `update` | signed manifest, resumable downloads, models, portable updater |
//! | `http`, `keys` | online modes: requests with no redirects and capped answers; API keys under DPAPI |
//! | `crash` | crash log + "Report a problem" |
//! | `improve` | opt-in anonymous error statistics: records, capped queue, weekly sender (no receiver yet) |

pub mod crash;
pub mod data;
pub mod fetch;
pub mod http;
pub mod improve;
pub mod job;
pub mod keys;
pub mod lang;
pub mod models;
pub mod pipe;
pub mod queue;
pub mod sandbox;
pub mod signed;
pub mod single_instance;
pub mod store;
pub mod version;

#[cfg(feature = "updater")]
pub mod update;
