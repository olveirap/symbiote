//! Disposable latent projection sidecar and high-level theory interpretability (`mod_exocortex`).
//!
//! Strictly isolated from `symbiote_core` canonical symbolic state: no dense latent vectors
//! or embeddings are ever stored inside `IntentExecutionGraph (C)`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use symbiote_core::{
    AlignmentEnergy, BaselineScope, BaselineViolationLevel, ChurnSignature, IntentExecutionGraph,
    InvariantStatus, SessionTrajectoryDelta, ThesisNode,
};
use symbiote_semantic_provider::SemanticRuntimeProfile;

/// Default model version tag used by [`project_agent_delta`].
pub const DEFAULT_PROJECTION_MODEL_VERSION: &str = "heuristic-v1";

/// Deterministic structural summary consumed under [`SemanticRuntimeProfile::HeuristicOnly`]
/// fallback mode so projections complete in `< 2 ms` without LLM calls.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProjectionSummary {
    /// Ratio of boundary churn to total (boundary + leaf) churn in `[0.0, 1.0]`.
    pub boundary_to_leaf_ratio: f32,
    /// Verification pass rate ($\tau$) in `[0.0, 1.0]`.
    pub verification_pass_rate: f32,
    /// Delta in cross-module coupling introduced by the session.
    pub coupling_delta: f32,
    /// Number of shared contract artifacts touched in this session.
    pub shared_contract_touches: u32,
}

impl Default for ProjectionSummary {
    fn default() -> Self {
        Self {
            boundary_to_leaf_ratio: 0.0,
            verification_pass_rate: 1.0,
            coupling_delta: 0.0,
            shared_contract_touches: 0,
        }
    }
}

/// 2D concept-space coordinates projecting an agent or session against the pinned baseline.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct TheoryProjectionCoords {
    /// X-axis in `[0.0, 1.0]`: `0.0` = internal leaf edit, `1.0` = boundary/contract mutation.
    pub boundary_impact: f32,
    /// Y-axis in `[0.0, 1.0]`: `1.0` = aligned with Repo + Company baseline, `0.0` = severe divergence.
    pub baseline_alignment: f32,
}

/// Compact architectural vector-clash card synthesized when `OscillatingConflict` fires.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PrimitiveTensionCard {
    pub contested_scope: String,
    pub baseline_statement: String,
    pub agent_a_push: String,
    pub agent_b_push: String,
    pub drift_score: f32,
    pub violation_level: BaselineViolationLevel,
    pub violated_rule_label: Option<String>,
}

/// Disposable sidecar caching `(boundary_impact, baseline_alignment)` and [`AlignmentEnergy`]
/// keyed by `(node_id, model_version)` outside canonical graph state.
#[derive(Debug)]
pub struct TheoryProjectionSidecar {
    model_version: String,
    cache: Mutex<BTreeMap<(String, String), (TheoryProjectionCoords, AlignmentEnergy)>>,
}

impl Default for TheoryProjectionSidecar {
    fn default() -> Self {
        Self::new(DEFAULT_PROJECTION_MODEL_VERSION)
    }
}

impl TheoryProjectionSidecar {
    /// Creates a new disposable sidecar bound to `model_version`.
    pub fn new(model_version: impl Into<String>) -> Self {
        Self {
            model_version: model_version.into(),
            cache: Mutex::new(BTreeMap::new()),
        }
    }

    /// Returns the active encoder/model version key.
    pub fn model_version(&self) -> &str {
        &self.model_version
    }

    /// Returns the number of cached entries across all versions.
    pub fn cached_entries(&self) -> usize {
        self.cache.lock().map(|g| g.len()).unwrap_or(0)
    }

    /// Looks up a cached projection for `(node_id, self.model_version)`.
    pub fn get(&self, node_id: &str) -> Option<(TheoryProjectionCoords, AlignmentEnergy)> {
        let key = (node_id.to_string(), self.model_version.clone());
        self.cache.lock().ok()?.get(&key).cloned()
    }

    /// Returns `true` if any stale entry exists under a different `model_version`.
    pub fn contains_version(&self, model_version: &str) -> bool {
        self.cache
            .lock()
            .map(|g| g.keys().any(|(_, v)| v == model_version))
            .unwrap_or(false)
    }

    /// Projects a single [`SessionTrajectoryDelta`] and caches the result under
    /// `(delta.session_id, self.model_version)`.
    pub fn project_and_cache(
        &self,
        baseline: &[ThesisNode],
        delta: &SessionTrajectoryDelta,
        structural_summary: Option<&ProjectionSummary>,
        now_utc: u64,
    ) -> AlignmentEnergy {
        let mut energy = project_agent_delta(baseline, delta, structural_summary, now_utc);
        energy.model_version = self.model_version.clone();
        let coords = TheoryProjectionCoords {
            boundary_impact: (1.0 - energy.boundary_stability).clamp(0.0, 1.0),
            baseline_alignment: energy.alignment_score.clamp(0.0, 1.0),
        };
        if let Ok(mut guard) = self.cache.lock() {
            guard.insert(
                (delta.session_id.clone(), self.model_version.clone()),
                (coords, energy.clone()),
            );
        }
        energy
    }

    /// Drops all cached projections and rebuilds them under `new_model_version`
    /// without mutating canonical graph state or hashes.
    pub fn clear_and_rebuild(
        &mut self,
        new_model_version: impl Into<String>,
        baseline: &[ThesisNode],
        deltas: &[SessionTrajectoryDelta],
        now_utc: u64,
    ) -> Vec<AlignmentEnergy> {
        let new_version = new_model_version.into();
        self.model_version = new_version;
        if let Ok(mut guard) = self.cache.lock() {
            guard.clear();
        }
        deltas
            .iter()
            .map(|delta| self.project_and_cache(baseline, delta, None, now_utc))
            .collect()
    }
}

/// Computes deterministic [`AlignmentEnergy`] for a [`SessionTrajectoryDelta`] against the
/// active `baseline` theses, using `structural_summary` when provided.
///
/// Never calls `SystemTime::now()`; `now_utc` is passed explicitly.
pub fn project_agent_delta(
    baseline: &[ThesisNode],
    delta: &SessionTrajectoryDelta,
    structural_summary: Option<&ProjectionSummary>,
    now_utc: u64,
) -> AlignmentEnergy {
    project_agent_delta_with_profile(
        baseline,
        delta,
        structural_summary,
        &SemanticRuntimeProfile::HeuristicOnly,
        DEFAULT_PROJECTION_MODEL_VERSION,
        now_utc,
    )
}

/// Profile-aware projection returning [`AlignmentEnergy`] with explicit `model_version`
/// and zero-LLM deterministic fallback under [`SemanticRuntimeProfile::HeuristicOnly`].
pub fn project_agent_delta_with_profile(
    baseline: &[ThesisNode],
    delta: &SessionTrajectoryDelta,
    structural_summary: Option<&ProjectionSummary>,
    _profile: &SemanticRuntimeProfile,
    model_version: &str,
    _now_utc: u64,
) -> AlignmentEnergy {
    let total_churn = (delta.boundary_churn + delta.leaf_churn).max(0.0);
    let computed_ratio = if total_churn > 0.0 {
        (delta.boundary_churn / total_churn).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (boundary_impact, tau, coupling_delta, shared_contract_touches) =
        if let Some(summary) = structural_summary {
            (
                summary.boundary_to_leaf_ratio.clamp(0.0, 1.0),
                summary.verification_pass_rate.clamp(0.0, 1.0),
                summary.coupling_delta.max(0.0),
                summary.shared_contract_touches,
            )
        } else {
            let outcome_tau = match delta.verification_outcome {
                InvariantStatus::Verified => 1.0,
                InvariantStatus::UnverifiedChurn => 0.5,
                InvariantStatus::BrokenConstraint => 0.1,
            };
            (computed_ratio, outcome_tau, 0.0, 0)
        };

    let boundary_stability = (1.0 - boundary_impact).clamp(0.0, 1.0);

    let touches_company_thesis = baseline.iter().any(|t| {
        t.baseline_scope == BaselineScope::Company
            && t.linked_artifact_ids
                .iter()
                .any(|aid| delta.touched_artifact_ids.contains(aid))
    });
    let touches_project_thesis = baseline.iter().any(|t| {
        t.baseline_scope == BaselineScope::Project
            && t.linked_artifact_ids
                .iter()
                .any(|aid| delta.touched_artifact_ids.contains(aid))
    });

    let outcome_penalty = match delta.verification_outcome {
        InvariantStatus::Verified => 0.0,
        InvariantStatus::UnverifiedChurn => 0.20,
        InvariantStatus::BrokenConstraint => 0.50,
    };
    let coupling_penalty = (coupling_delta * 0.25).clamp(0.0, 0.25);
    let contract_penalty = (shared_contract_touches as f32 * 0.08).clamp(0.0, 0.24);

    let alignment_score =
        (0.45 * delta.session_eta.clamp(0.0, 1.0) + 0.35 * tau + 0.20 * boundary_stability
            - outcome_penalty
            - coupling_penalty
            - contract_penalty)
            .clamp(0.0, 1.0);

    let is_conflicting_or_unverified = matches!(
        delta.verification_outcome,
        InvariantStatus::BrokenConstraint | InvariantStatus::UnverifiedChurn
    ) || delta.boundary_churn > 0.0;

    let violation_level = if touches_company_thesis && is_conflicting_or_unverified {
        BaselineViolationLevel::CompanyViolation
    } else if touches_project_thesis && boundary_impact >= 0.5 {
        BaselineViolationLevel::UpstreamRipple
    } else if alignment_score < 0.75 || boundary_impact > 0.25 {
        BaselineViolationLevel::LocalVariance
    } else {
        BaselineViolationLevel::None
    };

    let drift_vector_label = match violation_level {
        BaselineViolationLevel::CompanyViolation => "company_contract_mutation".to_string(),
        BaselineViolationLevel::UpstreamRipple => "upstream_ripple:+boundary".to_string(),
        BaselineViolationLevel::LocalVariance => {
            if coupling_delta > 0.0 {
                "drifting:+coupling".to_string()
            } else if delta.verification_outcome == InvariantStatus::UnverifiedChurn {
                "BlindDrift:unverified".to_string()
            } else {
                "local_variance".to_string()
            }
        }
        BaselineViolationLevel::None => "LeafRefinement".to_string(),
    };

    AlignmentEnergy {
        node_id: delta.session_id.clone(),
        model_version: model_version.to_string(),
        alignment_score,
        boundary_stability,
        drift_vector_label,
        violation_level,
    }
}

/// Checks whether a [`ChurnSignature`] touches an `ArtifactNode` governed by a
/// `BaselineScope::Company` [`ThesisNode`], returning the violated thesis statement if so.
pub fn find_violated_company_thesis(
    graph: &IntentExecutionGraph,
    artifact_ids: &[&str],
) -> Option<ThesisNode> {
    graph
        .theses
        .iter()
        .find(|t| {
            t.baseline_scope == BaselineScope::Company
                && t.linked_artifact_ids
                    .iter()
                    .any(|aid| artifact_ids.contains(&aid.as_str()))
        })
        .cloned()
}

/// Synthesizes a compact [`PrimitiveTensionCard`] describing what architectural primitives
/// collided during an [`ChurnSignature::OscillatingConflict`].
pub fn synthesize_tension_card(
    graph: &IntentExecutionGraph,
    conflict: &ChurnSignature,
    agent_a_push: impl Into<String>,
    agent_b_push: impl Into<String>,
    drift_score: f32,
) -> Option<PrimitiveTensionCard> {
    let ChurnSignature::OscillatingConflict {
        contested_artifact_id,
        ..
    } = conflict
    else {
        return None;
    };

    let governing_thesis = graph
        .theses
        .iter()
        .find(|t| t.linked_artifact_ids.contains(contested_artifact_id));

    let (baseline_statement, violation_level, violated_rule_label) = match governing_thesis {
        Some(thesis) if thesis.baseline_scope == BaselineScope::Company => (
            thesis.statement.clone(),
            BaselineViolationLevel::CompanyViolation,
            Some(format!("Breaking: Company Rule ({})", thesis.thesis_id)),
        ),
        Some(thesis) if thesis.baseline_scope == BaselineScope::Project => (
            thesis.statement.clone(),
            BaselineViolationLevel::UpstreamRipple,
            Some(format!("Project Baseline ({})", thesis.thesis_id)),
        ),
        Some(thesis) => (
            thesis.statement.clone(),
            BaselineViolationLevel::LocalVariance,
            None,
        ),
        None => (
            "No pinned baseline thesis for contested artifact".to_string(),
            BaselineViolationLevel::LocalVariance,
            None,
        ),
    };

    Some(PrimitiveTensionCard {
        contested_scope: contested_artifact_id.clone(),
        baseline_statement,
        agent_a_push: agent_a_push.into(),
        agent_b_push: agent_b_push.into(),
        drift_score: drift_score.clamp(0.0, 1.0),
        violation_level,
        violated_rule_label,
    })
}
