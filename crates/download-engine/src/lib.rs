//! UI-independent segmented download engine.
//!
//! A download lives in `<name>.part` plus `<name>.dmpart.json` until it is complete and
//! verified, then is moved to `<name>` without ever overwriting an existing file.
mod download;
mod error;
mod limiter;
mod probe;
mod segments;
mod state;

pub use download::{discard_partial, Engine, Options, Outcome, Progress, Request};
pub use error::Error;
pub use limiter::Limiter;
pub use tokio_util::sync::CancellationToken;
