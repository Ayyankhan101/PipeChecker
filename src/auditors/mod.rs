//! Pipeline auditors - each module validates a specific aspect of CI/CD configurations
//!
//! # Auditors
//! - `dag`: Dependency graph analysis (cycles, missing deps)
//! - `permissions`: GitHub Actions permissions declarations
//! - `pinning`: Action/Docker image pinning validation (requires `network` feature)
//! - `secrets`: Secret and environment variable auditing
//! - `syntax`: Pipeline structure validation
//! - `timeout`: Missing job timeout detection
//! - `runtime`: Timeouts far longer than observed run times (opt-in, needs run history)
//! - `include`: GitLab CI include: block detection
//! - `schema`: JSON schema-like structural validation

pub mod artifacts;
pub mod concurrency;
pub mod cost;
pub mod credentials;
pub mod dag;
pub mod deprecated;
pub mod docker;
pub mod include;
pub mod injection;
pub mod matrix;
pub mod permissions;
pub mod runtime;
pub mod schema;
pub mod secret_model;
pub mod secrets;
pub mod syntax;
pub mod timeout;
pub mod trees;
mod unwrap;
pub mod user_head;

pub mod pinning;
