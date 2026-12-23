//! Layer 6A: Domain-agnostic Exocortex Governance Kernel (`mod-06-exocortex-manifold`).
//!
//! Synthesizes deterministic [`ExocortexDirective`]s from the `IntentExecutionGraph` ($C$),
//! rolling convergence ($\eta$), and an optional read-only [`SymbioteLeaseView`].

use serde::{Deserialize, Serialize};
use symbiote_core::{
    BottleneckSlice, ChurnSignature, IntentExecutionGraph, IntentLifecycleState, MirrorState,
    PostureAxis, SourceTrustTier,
};
use uuid::Uuid;

/// Read-only state projection from an optional peer Symbiote telemetry lease.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SymbioteLeaseView {
    pub lease_timestamp_utc: u64,
    pub ttl_seconds: u32,
    pub mirror_state: MirrorState,
    pub dominant_posture: PostureAxis,
    pub strain_score: f32,
    pub active_strict_focus: Option<String>,
}

impl SymbioteLeaseView {
    /// Returns `true` when the lease is valid at `now_utc` and has not expired
    /// (allowing up to 5 seconds of forward clock skew).
    pub fn is_valid_at(&self, now_utc: u64) -> bool {
        self.lease_timestamp_utc <= now_utc.saturating_add(5)
            && now_utc
                <= self
                    .lease_timestamp_utc
                    .saturating_add(self.ttl_seconds as u64)
    }
}

/// Operating coupling mode of the Exocortex Manifold.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatingMode {
    StandaloneGraphOnly,
    SymbioticPaired,
}

/// Cause of an immediate [`ClearanceGate::EmergencyHalt`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum HaltReason {
    BrokenConstraint,
    HardwareSafetyFault,
    LeaseTampered,
}

/// Pre-execution operational permission state emitted by Layer 6A.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ClearanceGate {
    Unrestricted,
    AdvisoryFriction,
    RequireVerification { bottleneck: BottleneckSlice },
    RequireTheoryReconciliation { conflict: ChurnSignature },
    ReadOnlyHalt,
    EmergencyHalt { reason: HaltReason },
}

/// Continuous throughput and kinematic pacing envelope.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PacingEnvelope {
    /// Multiplier in `[0.0, 1.0]` governing joint velocity, API rate limits, or concurrency.
    pub velocity_scalar: f32,
    /// Maximum allowed `accumulated_churn` before transitioning to `RequireVerification`.
    pub max_unverified_churn_budget: f32,
    /// Minimum verification trust tier required to close an `IntentNode`.
    pub confirmation_threshold: SourceTrustTier,
}

/// Canonical output of Layer 6A [`ExocortexKernel::compute_directive`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExocortexDirective {
    pub directive_seq: u64,
    pub timestamp_utc: u64,
    pub operating_mode: OperatingMode,
    pub clearance_gate: ClearanceGate,
    pub pacing: PacingEnvelope,
    pub convergence_ema: f32,
    #[serde(default)]
    pub mean_crystallization_theta: f32,
    #[serde(default)]
    pub dominant_churn_signature: ChurnSignature,
    pub active_bottleneck: Option<BottleneckSlice>,
    pub projected_context_markdown: String,
}

/// Classification of an external actor's proposed action.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    ReadContext,
    MutateArtifact,
    ExecuteVerification,
    UpdateThesisContract,
    ExternalDispatch,
    PhysicalActuation,
}

/// Inbound pre-execution request from an Arena actor (MCP agent, comms bot, motion planner).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ActorActionProposal {
    pub proposal_id: Uuid,
    pub actor_id: String,
    pub action_kind: ActionKind,
    pub target_artifact_id: Option<String>,
    pub target_verification_id: Option<String>,
    pub estimated_magnitude: f32,
}

/// Synchronous pre-execution gate verdict returned by [`ExocortexKernel::evaluate_proposal`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ActionVerdict {
    Allowed {
        injected_context: Option<String>,
        pacing_scalar: f32,
    },
    AllowedWithFriction {
        socratic_warning: String,
        pacing_scalar: f32,
    },
    Denied {
        reason: String,
        required_verification: Option<String>,
        socratic_challenge: String,
    },
}

/// Configuration thresholds for [`ExocortexKernel`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExocortexConfig {
    pub default_churn_budget: f32,
    pub strained_churn_multiplier: f32,
    pub min_convergence_eta_gate: f32,
    pub high_strain_threshold: f32,
    pub critical_strain_threshold: f32,
}

impl Default for ExocortexConfig {
    fn default() -> Self {
        Self {
            default_churn_budget: 50.0,
            strained_churn_multiplier: 0.50,
            min_convergence_eta_gate: 0.35,
            high_strain_threshold: 0.75,
            critical_strain_threshold: 0.90,
        }
    }
}

/// Deterministic Layer 6A Governance Kernel.
#[derive(Clone, Debug, Default)]
pub struct ExocortexKernel {
    config: ExocortexConfig,
    seq: u64,
    active_halt: Option<HaltReason>,
}

impl ExocortexKernel {
    pub fn new(config: ExocortexConfig) -> Self {
        Self {
            config,
            seq: 0,
            active_halt: None,
        }
    }

    pub fn trigger_emergency_halt(&mut self, reason: HaltReason) {
        self.active_halt = Some(reason);
    }

    pub fn clear_emergency_halt(&mut self) {
        self.active_halt = None;
    }

    pub fn active_halt(&self) -> Option<HaltReason> {
        self.active_halt
    }

    /// Deterministically synthesizes an [`ExocortexDirective`] from Graph $C$, rolling
    /// convergence $\eta$, theory crystallization $\Theta$, and an optional [`SymbioteLeaseView`].
    pub fn compute_directive(
        &mut self,
        now_utc: u64,
        graph: &IntentExecutionGraph,
        recent_eta: f32,
        symbiote_view: Option<&SymbioteLeaseView>,
    ) -> ExocortexDirective {
        self.seq = self.seq.saturating_add(1);
        let eta = recent_eta.clamp(0.0, 1.0);
        let active_bottleneck = graph.slice_bottleneck();
        let mean_crystallization_theta = graph.mean_crystallization_theta();
        let dominant_churn_signature = active_bottleneck
            .as_ref()
            .map_or(ChurnSignature::LeafRefinement, |b| {
                b.churn_signature.clone()
            });

        let valid_view = symbiote_view.filter(|v| v.is_valid_at(now_utc));
        let operating_mode = if valid_view.is_some() {
            OperatingMode::SymbioticPaired
        } else {
            OperatingMode::StandaloneGraphOnly
        };

        let is_strained_or_override = valid_view.is_some_and(|v| {
            v.strain_score >= self.config.high_strain_threshold
                || v.dominant_posture == PostureAxis::Override
        });

        let mut churn_budget = self.config.default_churn_budget;
        if is_strained_or_override {
            churn_budget *= self.config.strained_churn_multiplier;
        }

        let theory_conflict = active_bottleneck
            .as_ref()
            .and_then(|s| match &s.churn_signature {
                ChurnSignature::OscillatingConflict { .. }
                | ChurnSignature::BoundaryShockwave { .. } => Some(s.churn_signature.clone()),
                ChurnSignature::LeafRefinement | ChurnSignature::BlindDrift => None,
            })
            .or_else(|| {
                let latest_delta = graph.trajectory_history.last()?;
                let touched_refs: Vec<&str> = latest_delta
                    .touched_artifact_ids
                    .iter()
                    .map(String::as_str)
                    .collect();
                let violated_thesis =
                    crate::theory_projection::find_violated_company_thesis(graph, &touched_refs)?;
                let is_conflicting = matches!(
                    latest_delta.verification_outcome,
                    symbiote_core::InvariantStatus::BrokenConstraint
                        | symbiote_core::InvariantStatus::UnverifiedChurn
                ) || latest_delta.boundary_churn > 0.0;
                if is_conflicting {
                    let contested_artifact_id = latest_delta
                        .touched_artifact_ids
                        .iter()
                        .find(|aid| violated_thesis.linked_artifact_ids.contains(aid))
                        .cloned()
                        .unwrap_or_else(|| violated_thesis.thesis_id.clone());
                    Some(ChurnSignature::OscillatingConflict {
                        conflicting_intent_a: violated_thesis.thesis_id,
                        conflicting_intent_b: latest_delta.active_intent_id.clone(),
                        contested_artifact_id,
                    })
                } else {
                    None
                }
            });

        let (clearance_gate, velocity_scalar, confirmation_threshold) =
            if let Some(reason) = self.active_halt {
                (
                    ClearanceGate::EmergencyHalt { reason },
                    0.0,
                    SourceTrustTier::VerifiedObjectiveProof,
                )
            } else if let Some(view) = valid_view.filter(|v| {
                matches!(
                    v.mirror_state,
                    MirrorState::RecoveryHalt | MirrorState::Resting
                ) || v.strain_score >= self.config.critical_strain_threshold
            }) {
                let _ = view;
                (
                    ClearanceGate::ReadOnlyHalt,
                    0.0,
                    SourceTrustTier::VerifiedObjectiveProof,
                )
            } else if let Some(conflict) = theory_conflict {
                (
                    ClearanceGate::RequireTheoryReconciliation { conflict },
                    eta.clamp(0.15, 0.50),
                    SourceTrustTier::VerifiedObjectiveProof,
                )
            } else if let Some(slice) = active_bottleneck.as_ref().filter(|s| {
                eta < self.config.min_convergence_eta_gate
                    || s.unverified_hours_or_churn >= churn_budget
            }) {
                (
                    ClearanceGate::RequireVerification {
                        bottleneck: slice.clone(),
                    },
                    eta.clamp(0.25, 0.75),
                    SourceTrustTier::VerifiedObjectiveProof,
                )
            } else if is_strained_or_override {
                (
                    ClearanceGate::AdvisoryFriction,
                    0.50,
                    SourceTrustTier::CorroboratedClaim,
                )
            } else {
                (
                    ClearanceGate::Unrestricted,
                    eta.clamp(0.40, 1.0),
                    SourceTrustTier::CorroboratedClaim,
                )
            };

        let pacing = PacingEnvelope {
            velocity_scalar,
            max_unverified_churn_budget: churn_budget,
            confirmation_threshold,
        };

        let projected_context_markdown = render_projected_markdown(
            operating_mode,
            &clearance_gate,
            &pacing,
            eta,
            mean_crystallization_theta,
            &dominant_churn_signature,
            active_bottleneck.as_ref(),
            graph,
            valid_view,
        );

        ExocortexDirective {
            directive_seq: self.seq,
            timestamp_utc: now_utc,
            operating_mode,
            clearance_gate,
            pacing,
            convergence_ema: eta,
            mean_crystallization_theta,
            dominant_churn_signature,
            active_bottleneck,
            projected_context_markdown,
        }
    }

    /// Evaluates an actor's pre-execution proposal in $< 2\text{ ms}$ with zero LLM calls.
    ///
    /// Enforces the Verification & Theory Escape Hatch: `ReadContext`,
    /// `ExecuteVerification`, and `UpdateThesisContract` are always allowed unless
    /// [`ClearanceGate::EmergencyHalt`] is active.
    pub fn evaluate_proposal(
        &self,
        proposal: &ActorActionProposal,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> ActionVerdict {
        evaluate_proposal_with_graph(proposal, directive, graph)
    }
}

fn compute_intent_drift_warning(
    proposal: &ActorActionProposal,
    directive: &ExocortexDirective,
    graph: &IntentExecutionGraph,
) -> Option<String> {
    if !matches!(
        directive.clearance_gate,
        ClearanceGate::Unrestricted | ClearanceGate::AdvisoryFriction
    ) || proposal.action_kind != ActionKind::MutateArtifact
    {
        return None;
    }
    let target = proposal.target_artifact_id.as_deref()?;
    let active_intents: Vec<(&str, &str)> = graph
        .intents
        .iter()
        .filter(|i| i.lifecycle_state == IntentLifecycleState::StrictContract)
        .map(|i| (i.intent_id.as_str(), i.label.as_str()))
        .collect();
    if active_intents.is_empty() {
        return None;
    }
    let linked_to_active = graph.artifacts.iter().any(|a| {
        a.artifact_id == target
            && a.linked_intent_ids
                .iter()
                .any(|id| active_intents.iter().any(|(aid, _)| aid == &id.as_str()))
    });
    if linked_to_active {
        return None;
    }
    let active_labels: Vec<&str> = active_intents.iter().map(|(_, label)| *label).collect();
    Some(format!(
        "Intent drift detected: active goal(s) [{}] do not own '{}'.",
        active_labels.join(", "),
        target
    ))
}

/// Evaluates an actor proposal against the active [`ExocortexDirective`] and graph intent ownership.
///
/// Enforces churn budget (on artifact mutations) and tangential intent-drift checks across Layer 6A
/// and Layer 6B drivers without altering hard-stop gate challenges.
pub fn evaluate_proposal_with_graph(
    proposal: &ActorActionProposal,
    directive: &ExocortexDirective,
    graph: &IntentExecutionGraph,
) -> ActionVerdict {
    let base_verdict = evaluate_proposal_with_directive(proposal, directive);
    let Some(drift) = compute_intent_drift_warning(proposal, directive, graph) else {
        return base_verdict;
    };

    match base_verdict {
        ActionVerdict::Allowed { pacing_scalar, .. } => ActionVerdict::AllowedWithFriction {
            socratic_warning: drift,
            pacing_scalar,
        },
        ActionVerdict::AllowedWithFriction {
            socratic_warning,
            pacing_scalar,
        } => ActionVerdict::AllowedWithFriction {
            socratic_warning: format!("{drift} {socratic_warning}"),
            pacing_scalar,
        },
        ActionVerdict::Denied {
            reason,
            required_verification,
            socratic_challenge,
        } => ActionVerdict::Denied {
            reason,
            required_verification,
            socratic_challenge: format!("{drift} {socratic_challenge}"),
        },
    }
}

/// Stateless proposal evaluator shared by [`ExocortexKernel`] and Layer 6B drivers.
pub fn evaluate_proposal_with_directive(
    proposal: &ActorActionProposal,
    directive: &ExocortexDirective,
) -> ActionVerdict {
    if let ClearanceGate::EmergencyHalt { reason } = &directive.clearance_gate {
        return ActionVerdict::Denied {
            reason: format!("EmergencyHalt active ({reason:?})."),
            required_verification: None,
            socratic_challenge:
                "All arena mutations and verifications are halted until the safety fault is cleared."
                    .to_string(),
        };
    }

    if matches!(
        proposal.action_kind,
        ActionKind::ReadContext
            | ActionKind::ExecuteVerification
            | ActionKind::UpdateThesisContract
    ) {
        return ActionVerdict::Allowed {
            injected_context: Some(directive.projected_context_markdown.clone()),
            pacing_scalar: directive.pacing.velocity_scalar,
        };
    }

    if matches!(
        directive.clearance_gate,
        ClearanceGate::Unrestricted | ClearanceGate::AdvisoryFriction
    ) && proposal.action_kind == ActionKind::MutateArtifact
        && proposal.estimated_magnitude > directive.pacing.max_unverified_churn_budget
    {
        let friction_note = if matches!(directive.clearance_gate, ClearanceGate::AdvisoryFriction) {
            format!(
                " under AdvisoryFriction (eta={:.2})",
                directive.convergence_ema
            )
        } else {
            String::new()
        };
        return ActionVerdict::Denied {
            reason: format!(
                "Blocked {:?} ({:.1} units){} exceeding unverified churn budget ({:.1}).",
                proposal.action_kind,
                proposal.estimated_magnitude,
                friction_note,
                directive.pacing.max_unverified_churn_budget
            ),
            required_verification: Some("explicit_scope_check".to_string()),
            socratic_challenge: format!(
                "Scope check: proposed {:.1}-unit change exceeds your {:.1} unverified churn budget. Confirm alignment via UpdateThesisContract or run verification first.",
                proposal.estimated_magnitude,
                directive.pacing.max_unverified_churn_budget
            ),
        };
    }

    match &directive.clearance_gate {
        ClearanceGate::Unrestricted => ActionVerdict::Allowed {
            injected_context: None,
            pacing_scalar: directive.pacing.velocity_scalar,
        },
        ClearanceGate::AdvisoryFriction => ActionVerdict::AllowedWithFriction {
            socratic_warning: format!(
                "AdvisoryFriction (eta={:.2}, theta={:.2}, actor={}): verify scope before expanding churn beyond {:.1}.",
                directive.convergence_ema,
                directive.mean_crystallization_theta,
                proposal.actor_id,
                directive.pacing.max_unverified_churn_budget
            ),
            pacing_scalar: directive.pacing.velocity_scalar,
        },
        ClearanceGate::RequireVerification { bottleneck } => ActionVerdict::Denied {
            reason: format!(
                "Blocked {:?} on '{}' while bottleneck '{}' remains unverified ({:?}).",
                proposal.action_kind,
                proposal
                    .target_artifact_id
                    .as_deref()
                    .unwrap_or(&bottleneck.artifact_label),
                bottleneck.artifact_label,
                bottleneck.churn_signature,
            ),
            required_verification: Some(bottleneck.broken_or_unrun_verification.clone()),
            socratic_challenge: format!(
                "Why add more unverified churn ({:.1}) to '{}' instead of running '{}' for intent '{}'?",
                bottleneck.unverified_hours_or_churn,
                bottleneck.artifact_label,
                bottleneck.broken_or_unrun_verification,
                bottleneck.intent_label
            ),
        },
        ClearanceGate::RequireTheoryReconciliation { conflict } => {
            let required_verification = directive
                .active_bottleneck
                .as_ref()
                .map(|b| b.broken_or_unrun_verification.clone())
                .or_else(|| Some("reconcile_shared_thesis_contract".to_string()));
            match conflict {
                ChurnSignature::OscillatingConflict {
                    conflicting_intent_a,
                    conflicting_intent_b,
                    contested_artifact_id,
                } => ActionVerdict::Denied {
                    reason: format!(
                        "Blocked {:?} on '{}': OscillatingConflict between '{}' and '{}' on contested artifact '{}'.",
                        proposal.action_kind,
                        proposal
                            .target_artifact_id
                            .as_deref()
                            .unwrap_or(contested_artifact_id),
                        conflicting_intent_a,
                        conflicting_intent_b,
                        contested_artifact_id,
                    ),
                    required_verification,
                    socratic_challenge: format!(
                        "Features '{}' and '{}' are oscillating across '{}' (theta={:.2}). Update the shared ThesisNode contract or pass verification before another blind edit.",
                        conflicting_intent_a,
                        conflicting_intent_b,
                        contested_artifact_id,
                        directive.mean_crystallization_theta,
                    ),
                },
                ChurnSignature::BoundaryShockwave {
                    source_contract_id,
                    impacted_downstream_ids,
                } => ActionVerdict::Denied {
                    reason: format!(
                        "Blocked {:?}: BoundaryShockwave from contract '{}' impacted {} downstream components ({}).",
                        proposal.action_kind,
                        source_contract_id,
                        impacted_downstream_ids.len(),
                        impacted_downstream_ids.join(", "),
                    ),
                    required_verification,
                    socratic_challenge: format!(
                        "Upstream BoundaryContract '{}' broke downstream invariants ({}). Reconcile the contract ThesisNode or pass downstream verification suites first.",
                        source_contract_id,
                        impacted_downstream_ids.join(", "),
                    ),
                },
                other => ActionVerdict::Denied {
                    reason: format!(
                        "Blocked {:?}: RequireTheoryReconciliation ({other:?}).",
                        proposal.action_kind
                    ),
                    required_verification,
                    socratic_challenge: "Reconcile the shared component ThesisNode before mutating artifacts.".to_string(),
                },
            }
        }
        ClearanceGate::ReadOnlyHalt => ActionVerdict::Denied {
            reason: "ReadOnlyHalt active: mutating actions, dispatches, and actuation are paused."
                .to_string(),
            required_verification: None,
            socratic_challenge:
                "The Symbiote is in RecoveryHalt/Resting recovery. Preserve boundaries until the window reopens."
                    .to_string(),
        },
        ClearanceGate::EmergencyHalt { .. } => unreachable!("handled above"),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_projected_markdown(
    mode: OperatingMode,
    gate: &ClearanceGate,
    pacing: &PacingEnvelope,
    eta: f32,
    mean_theta: f32,
    dominant_churn: &ChurnSignature,
    bottleneck: Option<&BottleneckSlice>,
    graph: &IntentExecutionGraph,
    symbiote_view: Option<&SymbioteLeaseView>,
) -> String {
    let mut out = String::new();
    out.push_str("# Symbiote Exocortex Active Lens\n\n");
    out.push_str(&format!("- **Operating Mode**: `{mode:?}`\n"));
    out.push_str(&format!("- **Clearance Gate**: `{}`\n", gate_label(gate)));
    out.push_str(&format!(
        "- **Pacing Envelope**: `velocity_scalar={:.2}`, `churn_budget={:.1}`, `min_trust={:?}`\n",
        pacing.velocity_scalar, pacing.max_unverified_churn_budget, pacing.confirmation_threshold
    ));
    out.push_str(&format!("- **Convergence EMA (eta)**: `{eta:.2}`\n"));
    out.push_str(&format!(
        "- **Mean Crystallization (Theta)**: `{mean_theta:.2}`\n"
    ));
    out.push_str(&format!(
        "- **Dominant Churn Signature**: `{}`\n",
        churn_label(dominant_churn)
    ));

    if let Some(slice) = bottleneck {
        out.push_str("\n## Active Bottleneck Slice\n");
        out.push_str(&format!("- **Intent**: {}\n", slice.intent_label));
        out.push_str(&format!("- **Artifact**: {}\n", slice.artifact_label));
        out.push_str(&format!(
            "- **Churn Signature**: `{}`\n",
            churn_label(&slice.churn_signature)
        ));
        out.push_str(&format!(
            "- **Unverified Churn**: {:.1}\n",
            slice.unverified_hours_or_churn
        ));
        out.push_str(&format!(
            "- **Required Verification**: `{}`\n",
            slice.broken_or_unrun_verification
        ));
        if let Some(ref tid) = slice.implicated_thesis_id {
            out.push_str(&format!(
                "- **Implicated Thesis**: `{tid}` (Theta={:.2})\n",
                slice.thesis_crystallization_theta
            ));
        }
    }

    if !graph.theses.is_empty() {
        out.push_str("\n## Component Theories (ThesisNodes)\n");
        for thesis in &graph.theses {
            out.push_str(&format!(
                "- `{}` [scope={}] (Theta={:.2}, contradictions={}): {}\n",
                thesis.thesis_id,
                thesis.scope_id,
                thesis.crystallization_score,
                thesis.contradiction_count,
                thesis.statement
            ));
        }
    }

    if !graph.scopes.is_empty() {
        out.push_str("\n## Project Scope Dependencies\n");
        for scope in &graph.scopes {
            if scope.upstream_contract_dependencies.is_empty() {
                out.push_str(&format!("- `{}` (root scope)\n", scope.scope_id));
            } else {
                out.push_str(&format!(
                    "- `{}` -> depends on [{}]\n",
                    scope.scope_id,
                    scope.upstream_contract_dependencies.join(", ")
                ));
            }
        }
    }

    let active_intents: Vec<&str> = graph
        .intents
        .iter()
        .filter(|i| {
            matches!(
                i.lifecycle_state,
                IntentLifecycleState::StrictContract | IntentLifecycleState::Candidate { .. }
            )
        })
        .map(|i| i.label.as_str())
        .collect();
    if !active_intents.is_empty() {
        out.push_str("\n## Active Intents\n");
        for label in active_intents {
            out.push_str(&format!("- {label}\n"));
        }
    }

    if let Some(view) = symbiote_view {
        out.push_str("\n## Symbiotic Pairing Guardrails\n");
        out.push_str(&format!(
            "- **Mirror State**: `{:?}` | **Posture**: `{:?}` | **Strain**: `{:.2}`\n",
            view.mirror_state, view.dominant_posture, view.strain_score
        ));
        if let Some(ref focus) = view.active_strict_focus {
            out.push_str(&format!("- **Active Strict Focus**: `{focus}`\n"));
        }
    }

    out
}

fn gate_label(gate: &ClearanceGate) -> &'static str {
    match gate {
        ClearanceGate::Unrestricted => "Unrestricted",
        ClearanceGate::AdvisoryFriction => "AdvisoryFriction",
        ClearanceGate::RequireVerification { .. } => "RequireVerification",
        ClearanceGate::RequireTheoryReconciliation { .. } => "RequireTheoryReconciliation",
        ClearanceGate::ReadOnlyHalt => "ReadOnlyHalt",
        ClearanceGate::EmergencyHalt { .. } => "EmergencyHalt",
    }
}

fn churn_label(sig: &ChurnSignature) -> &'static str {
    match sig {
        ChurnSignature::LeafRefinement => "LeafRefinement",
        ChurnSignature::OscillatingConflict { .. } => "OscillatingConflict",
        ChurnSignature::BoundaryShockwave { .. } => "BoundaryShockwave",
        ChurnSignature::BlindDrift => "BlindDrift",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symbiote_core::{ArtifactNode, DomainId, IntentNode, VerificationNode, VerificationStatus};

    fn sample_bottleneck_graph() -> IntentExecutionGraph {
        let mut graph = IntentExecutionGraph::new(10.0);
        graph.intents.push(IntentNode {
            intent_id: "intent_auth".to_string(),
            label: "Harden auth module".to_string(),
            domain_slot: DomainId::Architecture,
            lifecycle_state: IntentLifecycleState::StrictContract,
            deadline_window_active: true,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "artifact_auth_rs".to_string(),
            label: "artifact_auth_rs".to_string(),
            linked_intent_ids: vec!["intent_auth".to_string()],
            accumulated_churn: 24.0,
            mean_convergence_eta: 0.25,
            last_touched_at: 1_700_000_000,
            ..Default::default()
        });
        graph.verifications.push(VerificationNode {
            verification_id: "verify_cargo_test".to_string(),
            label: "verify_cargo_test".to_string(),
            linked_artifact_id: "artifact_auth_rs".to_string(),
            status: VerificationStatus::Untested,
            last_run_at: 0,
            ..Default::default()
        });
        graph
    }

    #[test]
    fn standalone_bottleneck_gates_mutation_but_allows_verification() {
        let graph = sample_bottleneck_graph();
        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(1_700_000_100, &graph, 0.25, None);

        assert_eq!(directive.operating_mode, OperatingMode::StandaloneGraphOnly);
        assert!(matches!(
            directive.clearance_gate,
            ClearanceGate::RequireVerification { .. }
        ));

        let mutate_prop = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "claude_code_mcp".to_string(),
            action_kind: ActionKind::MutateArtifact,
            target_artifact_id: Some("artifact_auth_rs".to_string()),
            target_verification_id: None,
            estimated_magnitude: 15.0,
        };
        let verdict = kernel.evaluate_proposal(&mutate_prop, &directive, &graph);
        match verdict {
            ActionVerdict::Denied {
                required_verification,
                socratic_challenge,
                ..
            } => {
                assert_eq!(required_verification.as_deref(), Some("verify_cargo_test"));
                assert!(socratic_challenge.contains("verify_cargo_test"));
            }
            other => panic!("expected Denied, got {other:?}"),
        }

        let verify_prop = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "claude_code_mcp".to_string(),
            action_kind: ActionKind::ExecuteVerification,
            target_artifact_id: Some("artifact_auth_rs".to_string()),
            target_verification_id: Some("verify_cargo_test".to_string()),
            estimated_magnitude: 1.0,
        };
        assert!(matches!(
            kernel.evaluate_proposal(&verify_prop, &directive, &graph),
            ActionVerdict::Allowed { .. }
        ));
    }

    #[test]
    fn symbiotic_lease_expiry_falls_back_to_standalone_deterministically() {
        let graph = IntentExecutionGraph::new(50.0);
        let view = SymbioteLeaseView {
            lease_timestamp_utc: 1_000,
            ttl_seconds: 60,
            mirror_state: MirrorState::RecoveryHalt,
            dominant_posture: PostureAxis::Preservation,
            strain_score: 0.95,
            active_strict_focus: Some("verification_rigor".to_string()),
        };

        let mut k1 = ExocortexKernel::default();
        let d_active = k1.compute_directive(1_050, &graph, 0.80, Some(&view));
        assert_eq!(d_active.operating_mode, OperatingMode::SymbioticPaired);
        assert_eq!(d_active.clearance_gate, ClearanceGate::ReadOnlyHalt);
        assert_eq!(d_active.pacing.velocity_scalar, 0.0);

        // Expired at t = 1_061 -> falls back to StandaloneGraphOnly
        let mut k2 = ExocortexKernel::default();
        let d_expired = k2.compute_directive(1_061, &graph, 0.80, Some(&view));
        assert_eq!(d_expired.operating_mode, OperatingMode::StandaloneGraphOnly);
        assert_eq!(d_expired.clearance_gate, ClearanceGate::Unrestricted);

        // Determinism check (Invariant 3)
        let mut k3 = ExocortexKernel::default();
        let d_repeat = k3.compute_directive(1_061, &graph, 0.80, Some(&view));
        assert_eq!(d_expired, d_repeat);
    }

    #[test]
    fn high_strain_or_override_triggers_advisory_friction() {
        let graph = IntentExecutionGraph::new(50.0);
        let view = SymbioteLeaseView {
            lease_timestamp_utc: 2_000,
            ttl_seconds: 120,
            mirror_state: MirrorState::Working,
            dominant_posture: PostureAxis::Override,
            strain_score: 0.78,
            active_strict_focus: None,
        };

        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(2_010, &graph, 0.85, Some(&view));
        assert_eq!(directive.clearance_gate, ClearanceGate::AdvisoryFriction);
        assert!((directive.pacing.velocity_scalar - 0.50).abs() < f32::EPSILON);
        assert!((directive.pacing.max_unverified_churn_budget - 25.0).abs() < f32::EPSILON);

        let prop = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "cursor_agent".to_string(),
            action_kind: ActionKind::MutateArtifact,
            target_artifact_id: Some("lib_rs".to_string()),
            target_verification_id: None,
            estimated_magnitude: 5.0,
        };
        assert!(matches!(
            kernel.evaluate_proposal(&prop, &directive, &graph),
            ActionVerdict::AllowedWithFriction { .. }
        ));
    }

    #[test]
    fn future_dated_lease_is_rejected_and_falls_back_to_standalone() {
        let graph = IntentExecutionGraph::new(50.0);
        let future_view = SymbioteLeaseView {
            lease_timestamp_utc: 100_000,
            ttl_seconds: 60,
            mirror_state: MirrorState::RecoveryHalt,
            dominant_posture: PostureAxis::Preservation,
            strain_score: 0.95,
            active_strict_focus: None,
        };
        assert!(!future_view.is_valid_at(1_000));

        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(1_000, &graph, 0.85, Some(&future_view));
        assert_eq!(directive.operating_mode, OperatingMode::StandaloneGraphOnly);
        assert_eq!(directive.clearance_gate, ClearanceGate::Unrestricted);
    }

    #[test]
    fn emergency_halt_blocks_even_verification_until_cleared() {
        let graph = sample_bottleneck_graph();
        let mut kernel = ExocortexKernel::default();
        kernel.trigger_emergency_halt(HaltReason::LeaseTampered);
        assert_eq!(kernel.active_halt(), Some(HaltReason::LeaseTampered));

        let halted_dir = kernel.compute_directive(1_000, &graph, 0.90, None);
        assert_eq!(
            halted_dir.clearance_gate,
            ClearanceGate::EmergencyHalt {
                reason: HaltReason::LeaseTampered
            }
        );
        assert_eq!(halted_dir.pacing.velocity_scalar, 0.0);

        for kind in [
            ActionKind::ReadContext,
            ActionKind::ExecuteVerification,
            ActionKind::UpdateThesisContract,
        ] {
            let prop = ActorActionProposal {
                proposal_id: Uuid::new_v4(),
                actor_id: "operator".to_string(),
                action_kind: kind,
                target_artifact_id: None,
                target_verification_id: Some("verify_cargo_test".to_string()),
                estimated_magnitude: 1.0,
            };
            assert!(matches!(
                kernel.evaluate_proposal(&prop, &halted_dir, &graph),
                ActionVerdict::Denied { .. }
            ));
        }

        kernel.clear_emergency_halt();
        assert_eq!(kernel.active_halt(), None);
        let resumed_dir = kernel.compute_directive(1_005, &graph, 0.25, None);
        assert!(matches!(
            resumed_dir.clearance_gate,
            ClearanceGate::RequireVerification { .. }
        ));
    }

    #[test]
    fn theory_reconciliation_gate_allows_escape_hatch_actions_only() {
        use symbiote_core::{ArtifactRole, InvariantStatus, SessionTrajectoryDelta, ThesisNode};

        let mut graph = IntentExecutionGraph::new(50.0);
        graph.theses.push(ThesisNode {
            thesis_id: "t1".into(),
            scope_id: "s1".into(),
            statement: "Auth boundary invariant".into(),
            linked_intent_ids: vec!["feat_a".into(), "feat_b".into()],
            linked_artifact_ids: vec!["art_boundary".into()],
            contradiction_count: 0,
            crystallization_score: 0.5,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_boundary".into(),
            label: "boundary.rs".into(),
            role: ArtifactRole::BoundaryContract,
            ..Default::default()
        });
        for (sid, iid, ts) in [
            ("1", "feat_a", 10),
            ("2", "feat_b", 20),
            ("3", "feat_a", 30),
        ] {
            graph.record_session_delta(SessionTrajectoryDelta {
                session_id: sid.into(),
                timestamp_utc: ts,
                active_intent_id: iid.into(),
                touched_artifact_ids: vec!["art_boundary".into()],
                boundary_churn: 5.0,
                leaf_churn: 0.0,
                verification_outcome: InvariantStatus::UnverifiedChurn,
                session_eta: 0.3,
                ..Default::default()
            });
        }

        let mut kernel = ExocortexKernel::default();
        let dir = kernel.compute_directive(35, &graph, 0.3, None);
        assert!(matches!(
            dir.clearance_gate,
            ClearanceGate::RequireTheoryReconciliation { .. }
        ));

        for allowed_kind in [
            ActionKind::ReadContext,
            ActionKind::ExecuteVerification,
            ActionKind::UpdateThesisContract,
        ] {
            let prop = ActorActionProposal {
                proposal_id: Uuid::new_v4(),
                actor_id: "pi_agent".into(),
                action_kind: allowed_kind,
                target_artifact_id: Some("art_boundary".into()),
                target_verification_id: None,
                estimated_magnitude: 1.0,
            };
            assert!(matches!(
                kernel.evaluate_proposal(&prop, &dir, &graph),
                ActionVerdict::Allowed { .. }
            ));
        }

        for blocked_kind in [
            ActionKind::MutateArtifact,
            ActionKind::ExternalDispatch,
            ActionKind::PhysicalActuation,
        ] {
            let prop = ActorActionProposal {
                proposal_id: Uuid::new_v4(),
                actor_id: "pi_agent".into(),
                action_kind: blocked_kind,
                target_artifact_id: Some("art_boundary".into()),
                target_verification_id: None,
                estimated_magnitude: 10.0,
            };
            assert!(matches!(
                kernel.evaluate_proposal(&prop, &dir, &graph),
                ActionVerdict::Denied { .. }
            ));
        }
    }

    #[test]
    fn intent_drift_and_churn_budget_check_pauses_tangential_agent() {
        let mut graph = IntentExecutionGraph::new(50.0);
        let v = symbiote_core::CommitAuthority::verify(
            &graph,
            symbiote_core::CandidateGraphDelta::new(
                "kernel_test",
                100,
                symbiote_core::GraphDelta {
                    upserted_intents: vec![symbiote_core::IntentNode {
                        intent_id: "auth_fix".into(),
                        label: "Fix Auth Expiry".into(),
                        domain_slot: symbiote_core::DomainId::Architecture,
                        deadline_window_active: false,
                        lifecycle_state: symbiote_core::IntentLifecycleState::StrictContract,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ),
            100,
        )
        .unwrap();
        graph.commit(v).unwrap();
        let mut kernel = ExocortexKernel::default();
        let dir = kernel.compute_directive(1_700_000_000, &graph, 0.85, None);
        assert_eq!(dir.clearance_gate, ClearanceGate::Unrestricted);

        // 1. Under-budget tangential MutateArtifact under Unrestricted yields AllowedWithFriction.
        let small_tangential = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "agent".into(),
            action_kind: ActionKind::MutateArtifact,
            target_artifact_id: Some("unrelated_ui_module".into()),
            target_verification_id: None,
            estimated_magnitude: 5.0,
        };
        match kernel.evaluate_proposal(&small_tangential, &dir, &graph) {
            ActionVerdict::AllowedWithFriction {
                socratic_warning, ..
            } => {
                assert!(socratic_warning.contains("Fix Auth Expiry"));
                assert!(socratic_warning.contains("unrelated_ui_module"));
            }
            other => panic!("expected AllowedWithFriction on small tangential edit, got {other:?}"),
        }

        // 2. Over-budget tangential MutateArtifact yields Denied + explicit_scope_check + drift.
        let massive_tangential = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "agent".into(),
            action_kind: ActionKind::MutateArtifact,
            target_artifact_id: Some("unrelated_ui_module".into()),
            target_verification_id: None,
            estimated_magnitude: 500.0,
        };
        match kernel.evaluate_proposal(&massive_tangential, &dir, &graph) {
            ActionVerdict::Denied {
                required_verification,
                socratic_challenge,
                ..
            } => {
                assert_eq!(
                    required_verification.as_deref(),
                    Some("explicit_scope_check")
                );
                assert!(socratic_challenge.contains("Fix Auth Expiry"));
                assert!(socratic_challenge.contains("unrelated_ui_module"));
            }
            other => panic!("expected explicit scope check denial, got {other:?}"),
        }

        // 3. Large PhysicalActuation / ExternalDispatch are NOT blocked by artifact churn budget.
        for non_mutation in [ActionKind::PhysicalActuation, ActionKind::ExternalDispatch] {
            let prop = ActorActionProposal {
                proposal_id: Uuid::new_v4(),
                actor_id: "driver".into(),
                action_kind: non_mutation,
                target_artifact_id: Some("unrelated_ui_module".into()),
                target_verification_id: None,
                estimated_magnitude: 500.0,
            };
            assert!(
                matches!(
                    kernel.evaluate_proposal(&prop, &dir, &graph),
                    ActionVerdict::Allowed { .. }
                ),
                "{non_mutation:?} must not be blocked by artifact churn budget"
            );
        }

        // 4. Hard-stop gates keep their original challenge without prepending intent drift.
        let recovery_halt_view = SymbioteLeaseView {
            lease_timestamp_utc: 1_700_000_000,
            ttl_seconds: 60,
            mirror_state: MirrorState::RecoveryHalt,
            dominant_posture: PostureAxis::Preservation,
            strain_score: 0.9,
            active_strict_focus: None,
        };
        let recovery_halt_dir =
            kernel.compute_directive(1_700_000_010, &graph, 0.85, Some(&recovery_halt_view));
        assert_eq!(
            recovery_halt_dir.clearance_gate,
            ClearanceGate::ReadOnlyHalt
        );
        match kernel.evaluate_proposal(&massive_tangential, &recovery_halt_dir, &graph) {
            ActionVerdict::Denied {
                socratic_challenge, ..
            } => {
                assert!(
                    !socratic_challenge.contains("Intent drift detected"),
                    "hard stop gates must preserve their original challenge: {socratic_challenge}"
                );
            }
            other => panic!("expected ReadOnlyHalt denial, got {other:?}"),
        }
    }
}
