//! Pipeline auditors - each module validates a specific aspect of CI/CD configurations
//!
//! # Auditors
//! - `dag`: Dependency graph analysis (cycles, missing deps)
//! - `expressions`: Names in `${{ }}` that do not exist, and conditions that are always true
//! - `permissions`: GitHub Actions permissions declarations
//! - `pinning`: Action/Docker image pinning validation (requires `network` feature)
//! - `secrets`: Secret and environment variable auditing
//! - `syntax`: Pipeline structure validation
//! - `timeout`: Missing job timeout detection
//! - `runtime`: Timeouts far longer than observed run times (opt-in, needs run history)
//! - `include`: GitLab CI include: block detection
//! - `schema`: JSON schema-like structural validation
//!
//! [`CHECKS`] lists the checks `audit_content` runs on a pipeline, in the order it runs them.

use crate::config::Rules;
use crate::error::Result;
use crate::models::{AuditOptions, Issue, Pipeline, Provider};

pub mod artifacts;
pub mod concurrency;
pub mod cost;
pub mod credentials;
pub mod dag;
pub mod deprecated;
pub mod docker;
pub mod expressions;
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

/// One check that `audit_content` runs on a parsed pipeline.
pub struct Check {
    /// The name of the auditor module, as listed in [`CHECKS`].
    pub name: &'static str,
    /// Providers it runs for; empty means all.
    pub providers: &'static [Provider],
    /// Whether the options switch it on: the `rules:` toggles of the config, and `check_docker_images`.
    pub enabled: fn(&AuditOptions) -> bool,
    /// Runs the check and returns its findings.
    pub run: fn(&Pipeline, &AuditOptions) -> Result<Vec<Issue>>,
}

/// The checks `audit_content` runs, in this order. A check runs when the pipeline's provider is one of its
/// `providers` (or it names none) and `enabled` is true; the first one that fails ends the audit.
pub const CHECKS: &[Check] = &[
    Check {
        name: "syntax",
        providers: &[],
        enabled: always,
        run: |pipeline, _| syntax::audit(pipeline),
    },
    // DAG / cycle detection
    Check {
        name: "dag",
        providers: &[],
        enabled: |o| toggle(o, |r| r.circular_dependencies),
        run: |pipeline, _| dag::audit(pipeline),
    },
    // Secrets: the learned detector is a second switch inside the check
    Check {
        name: "secrets",
        providers: &[],
        enabled: |o| toggle(o, |r| r.missing_secrets),
        run: run_secrets,
    },
    // Timeout auditor — respect config toggle
    Check {
        name: "timeout",
        providers: &[],
        enabled: |o| toggle(o, |r| r.timeout_validation),
        run: |pipeline, _| timeout::audit(pipeline),
    },
    // Permissions (GitHub Actions only: the check itself skips other providers)
    Check {
        name: "permissions",
        providers: &[],
        enabled: |o| toggle(o, |r| r.permissions_check),
        run: |pipeline, _| permissions::audit(pipeline),
    },
    // GitLab include: blocks (always runs for GitLab)
    Check {
        name: "include",
        providers: &[Provider::GitLabCI],
        enabled: always,
        run: |pipeline, _| include::audit(pipeline),
    },
    // Structural validation (runs after syntax, needs valid YAML)
    Check {
        name: "schema",
        providers: &[],
        enabled: |o| toggle(o, |r| r.schema_validation),
        run: |pipeline, _| schema::audit(pipeline),
    },
    // Checks for cancel-in-progress (GitHub Actions only: the check itself skips other providers)
    Check {
        name: "concurrency",
        providers: &[],
        enabled: |o| toggle(o, |r| r.concurrency_validation),
        run: |pipeline, _| concurrency::audit(pipeline),
    },
    // Artifacts and cache
    Check {
        name: "artifacts",
        providers: &[],
        enabled: |o| toggle(o, |r| r.artifacts_check),
        run: |pipeline, _| artifacts::audit(pipeline),
    },
    // Script injection (PC029): switch it off with `PC029: off`
    Check {
        name: "injection",
        providers: &[Provider::GitHubActions],
        enabled: always,
        run: |pipeline, _| injection::audit(pipeline),
    },
    // Names that do not exist (PC033) and conditions that are always true (PC034)
    Check {
        name: "expressions",
        providers: &[Provider::GitHubActions],
        enabled: always,
        run: |pipeline, _| expressions::audit(pipeline),
    },
    // Checkout credentials (PC030): off unless `PC030: info` is set
    Check {
        name: "credentials",
        providers: &[Provider::GitHubActions],
        enabled: always,
        run: |pipeline, _| credentials::audit(pipeline),
    },
    // Matrix strategy auditor — GitHub Actions only
    Check {
        name: "matrix",
        providers: &[Provider::GitHubActions],
        enabled: always,
        run: |pipeline, _| matrix::audit(pipeline),
    },
    // Action and Docker image pinning: off with --no-pinning, or with the docker_latest_tag toggle
    Check {
        name: "pinning",
        providers: &[],
        enabled: |o| o.check_docker_images && toggle(o, |r| r.docker_latest_tag),
        run: |pipeline, _| pinning::audit(pipeline),
    },
    // Deprecated features auditor — respect config toggle
    Check {
        name: "deprecated",
        providers: &[],
        enabled: |o| toggle(o, |r| r.deprecated_feature_check),
        run: |pipeline, _| deprecated::audit(pipeline),
    },
    // Cost and efficiency
    Check {
        name: "cost",
        providers: &[],
        enabled: |o| toggle(o, |r| r.cost_efficiency_check),
        run: |pipeline, _| cost::audit(pipeline),
    },
];

fn always(_: &AuditOptions) -> bool {
    true
}

/// A `rules:` toggle of the config; on when there is no config.
fn toggle(options: &AuditOptions, pick: fn(&Rules) -> bool) -> bool {
    options.rules.as_ref().map(pick).unwrap_or(true)
}

/// The secrets check with the learned detector (PC006) switched by `ml_secret_detection`, on without a config.
fn run_secrets(pipeline: &Pipeline, options: &AuditOptions) -> Result<Vec<Issue>> {
    secrets::audit_with(pipeline, toggle(options, |r| r.ml_secret_detection))
}
