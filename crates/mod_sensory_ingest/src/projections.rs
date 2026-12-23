//! Decoupled `githubnext/projections` structural comparison JSON adapter.
//!
//! Treats `githubnext/projections` strictly as an external artifact producer.
//! Never imports Node/React or prototype internals into `symbiote_core` or `symbioted`'s hot loop.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use symbiote_core::SourceTrustTier;

/// Pinned external `projections` CLI version documented for CI and local verification.
pub const PINNED_PROJECTIONS_CLI_VERSION: &str = "0.1.0";

/// Relative paths checked when auto-discovering workspace comparison artifacts.
pub const PROJECTION_SEARCH_PATHS: &[&str] = &[
    ".projections/comparison.json",
    ".projections/latest.json",
    ".symbiote/projections/comparison.json",
    ".symbiote/projections/latest.json",
];

/// Determinism provenance of a `projections` extractor.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExtractorProvenance {
    /// Deterministic pure AST/static extractor (high trust).
    #[default]
    Pure,
    /// Depends on runtime environment configuration (advisory until verified).
    Environmental,
    /// Observed from dynamic/runtime traces (advisory until corroborated).
    Observed,
}

impl ExtractorProvenance {
    /// Maps extractor provenance to its deterministic trust weight ($\tau$).
    #[inline]
    pub const fn trust_tau(self) -> f32 {
        match self {
            Self::Pure => 1.00,
            Self::Environmental => 0.70,
            Self::Observed => 0.65,
        }
    }

    /// Maps extractor provenance to Symbiote's [`SourceTrustTier`].
    #[inline]
    pub const fn trust_tier(self) -> SourceTrustTier {
        match self {
            Self::Pure => SourceTrustTier::VerifiedObjectiveProof,
            Self::Environmental | Self::Observed => SourceTrustTier::CorroboratedClaim,
        }
    }
}

/// Structural domain category of a `projections` comparison delta.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionCategory {
    #[default]
    #[serde(alias = "api", alias = "PublicApi")]
    PublicApi,
    #[serde(alias = "di", alias = "DependencyInjection")]
    DependencyInjection,
    #[serde(alias = "schema", alias = "db_schema", alias = "DatabaseSchema")]
    DatabaseSchema,
    #[serde(alias = "ci", alias = "Pipeline")]
    Pipeline,
    #[serde(alias = "policy", alias = "security", alias = "SecurityPolicy")]
    SecurityPolicy,
    #[serde(alias = "repo_map", alias = "map", alias = "RepoMap")]
    RepoMap,
}

impl ProjectionCategory {
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::PublicApi => "api",
            Self::DependencyInjection => "di",
            Self::DatabaseSchema => "schema",
            Self::Pipeline => "pipeline",
            Self::SecurityPolicy => "policy",
            Self::RepoMap => "map",
        }
    }

    /// Returns `true` for categories representing high-leverage boundary contracts.
    pub const fn is_boundary_contract(self) -> bool {
        matches!(
            self,
            Self::PublicApi
                | Self::DependencyInjection
                | Self::DatabaseSchema
                | Self::SecurityPolicy
        )
    }
}

/// Single normalized structural diff entry from a `projections` comparison report.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProjectionDeltaEntry {
    #[serde(default, alias = "id")]
    pub delta_id: String,
    #[serde(default, alias = "kind")]
    pub category: ProjectionCategory,
    #[serde(default)]
    pub provenance: ExtractorProvenance,
    #[serde(default)]
    pub breaking: bool,
    #[serde(default, alias = "description")]
    pub summary: String,
    #[serde(default, alias = "path")]
    pub artifact_path: Option<String>,
    #[serde(default, alias = "scope")]
    pub scope_id: Option<String>,
}

/// Normalized comparison report emitted by `githubnext/projections` CI or local CLI runs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProjectionComparisonReport {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    #[serde(default)]
    pub cli_version: Option<String>,
    #[serde(default)]
    pub generated_at_utc: u64,
    #[serde(default)]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub head_ref: Option<String>,
    #[serde(default, alias = "viewer_path", alias = "html_report")]
    pub viewer_artifact_path: Option<String>,
    #[serde(default, alias = "changes", alias = "steps")]
    pub deltas: Vec<ProjectionDeltaEntry>,
}

fn default_schema_version() -> String {
    "1.0".to_string()
}

/// Parses a normalized `projections` comparison JSON payload.
pub fn parse_projection_comparison_json(raw: &str) -> Result<ProjectionComparisonReport, String> {
    serde_json::from_str::<ProjectionComparisonReport>(raw)
        .map_err(|e| format!("Invalid projections comparison JSON: {e}"))
}

/// Loads the first available workspace `projections` comparison artifact.
/// Returns `Ok(None)` cleanly when no artifact exists (offline fallback).
pub fn load_workspace_projections(
    workspace_root: &Path,
) -> Result<Option<ProjectionComparisonReport>, String> {
    for rel in PROJECTION_SEARCH_PATHS {
        let candidate = workspace_root.join(rel);
        if candidate.is_file() {
            let raw = fs::read_to_string(&candidate)
                .map_err(|e| format!("Failed reading {}: {e}", candidate.display()))?;
            let report = parse_projection_comparison_json(&raw)?;
            return Ok(Some(report));
        }
    }
    Ok(None)
}

/// Formats a compact one-line summary for the TUI footer rail (e.g. `proj: api -2 breaking, +1 schema`).
pub fn format_compact_projection_summary(report: &ProjectionComparisonReport) -> String {
    let mut api_breaking = 0usize;
    let mut schema_changes = 0usize;
    let mut di_changes = 0usize;
    let mut policy_changes = 0usize;
    let mut other_changes = 0usize;

    for delta in &report.deltas {
        match delta.category {
            ProjectionCategory::PublicApi if delta.breaking => api_breaking += 1,
            ProjectionCategory::DatabaseSchema => schema_changes += 1,
            ProjectionCategory::DependencyInjection => di_changes += 1,
            ProjectionCategory::SecurityPolicy => policy_changes += 1,
            _ => other_changes += 1,
        }
    }

    let mut parts = Vec::new();
    if api_breaking > 0 {
        parts.push(format!("api -{api_breaking} breaking"));
    }
    if schema_changes > 0 {
        parts.push(format!("+{schema_changes} schema"));
    }
    if di_changes > 0 {
        parts.push(format!("+{di_changes} di"));
    }
    if policy_changes > 0 {
        parts.push(format!("+{policy_changes} policy"));
    }
    if other_changes > 0 {
        parts.push(format!("+{other_changes} other"));
    }

    if parts.is_empty() {
        "proj: clean (0 deltas)".to_string()
    } else {
        format!("proj: {}", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provenance_maps_to_expected_trust_tiers() {
        assert!((ExtractorProvenance::Pure.trust_tau() - 1.0).abs() < 1e-6);
        assert_eq!(
            ExtractorProvenance::Pure.trust_tier(),
            SourceTrustTier::VerifiedObjectiveProof
        );
        assert!((ExtractorProvenance::Environmental.trust_tau() - 0.70).abs() < 1e-6);
        assert_eq!(
            ExtractorProvenance::Environmental.trust_tier(),
            SourceTrustTier::CorroboratedClaim
        );
        assert!((ExtractorProvenance::Observed.trust_tau() - 0.65).abs() < 1e-6);
    }

    #[test]
    fn parses_normalized_json_and_formats_compact_summary() {
        let raw = r#"{
            "schema_version": "1.0",
            "cli_version": "0.1.0",
            "generated_at_utc": 1760000000,
            "viewer_artifact_path": ".projections/index.html",
            "deltas": [
                { "delta_id": "d1", "category": "api", "provenance": "pure", "breaking": true, "summary": "removed v1/login" },
                { "delta_id": "d2", "category": "api", "provenance": "pure", "breaking": true, "summary": "changed token signature" },
                { "delta_id": "d3", "category": "schema", "provenance": "observed", "breaking": false, "summary": "added audit column" }
            ]
        }"#;
        let report = parse_projection_comparison_json(raw).expect("valid json");
        assert_eq!(report.deltas.len(), 3);
        assert_eq!(
            format_compact_projection_summary(&report),
            "proj: api -2 breaking, +1 schema"
        );
    }

    #[test]
    fn rejects_malformed_json_and_returns_none_when_absent() {
        assert!(parse_projection_comparison_json("{not valid").is_err());
        let tmp =
            std::env::temp_dir().join(format!("symbiote_proj_missing_{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        assert_eq!(load_workspace_projections(&tmp).unwrap(), None);
        let _ = fs::remove_dir_all(&tmp);
    }
}
