//! High-level theory interpretability IPC snapshot payloads and TUI renderers (`symbioted`).
//!
//! Provides:
//! - Theory Map / "Brushstroke" Radar (`m` tab)
//! - Primitive Tension Card (`t` tab & adjudication footer)
//! - Single-keystroke adjudication actions: `[1] Snap to Baseline`, `[2] Fork Theory`,
//!   `[3] Update Baseline`, `[p] Open Projection`.

#![allow(dead_code)]

use mod_exocortex::{commit_graph_delta, ExocortexError, PrimitiveTensionCard};
use serde::{Deserialize, Serialize};
use symbiote_core::{
    AlignmentEnergy, ArtifactNode, BaselineScope, BaselineViolationLevel, GraphDelta,
    IntentExecutionGraph, ThesisNode,
};

/// Single plotted agent/session point on the 2D Theory Map ("Brushstroke" Radar).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TheoryRadarPoint {
    pub label: String,
    pub boundary_impact: f32,
    pub baseline_alignment: f32,
    pub tau: f32,
    pub drift_label: String,
    pub violation_level: BaselineViolationLevel,
}

/// IPC snapshot extension carrying disposable projection energy and tension cards.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TheoryMapSnapshot {
    pub model_version: String,
    pub alignment_energies: Vec<AlignmentEnergy>,
    pub radar_points: Vec<TheoryRadarPoint>,
    pub tension_cards: Vec<PrimitiveTensionCard>,
}

/// Adjudication keystroke actions surfaced on the Primitive Tension Card.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum TensionCardAction {
    /// `[1]` Keeps current `ThesisNode` unchanged and blocks further drifting edits.
    SnapToBaseline,
    /// `[2]` Splits ownership/artifact leases so both intents can proceed without oscillating.
    ForkTheory { split_owner_intent_id: String },
    /// `[3]` Promotes the coalesced delta into a new `ThesisNode` revision with rationale.
    UpdateBaseline { rationale: String },
    /// `[p]` Opens the on-demand structural projection diff viewer.
    OpenProjection,
}

/// Resulting state transition summary from [`apply_tension_card_action`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TensionActionOutcome {
    pub action_label: String,
    pub directive_constraint: Option<String>,
    pub created_thesis_id: Option<String>,
    pub forked_artifact_id: Option<String>,
    pub opens_projection_viewer: bool,
}

/// Renders the `m` tab ASCII 2D scatter plot projecting active agents/sessions
/// against the pinned `★ Baseline (Repo + Company)`.
pub fn render_theory_map_radar(points: &[TheoryRadarPoint]) -> String {
    const WIDTH: usize = 54;
    const HEIGHT: usize = 7;

    let mut grid = vec![vec![' '; WIDTH]; HEIGHT];
    let mut labels: Vec<String> = Vec::new();

    for pt in points {
        let col = ((pt.boundary_impact.clamp(0.0, 1.0)) * (WIDTH.saturating_sub(2) as f32)).round()
            as usize;
        let row = ((1.0 - pt.baseline_alignment.clamp(0.0, 1.0))
            * (HEIGHT.saturating_sub(1) as f32))
            .round() as usize;
        let glyph = match pt.violation_level {
            BaselineViolationLevel::None => '•',
            BaselineViolationLevel::LocalVariance => '○',
            BaselineViolationLevel::CompanyViolation | BaselineViolationLevel::UpstreamRipple => {
                '✖'
            }
        };
        if row < HEIGHT && col < WIDTH {
            grid[row][col] = glyph;
        }
        let scope_tag = match pt.violation_level {
            BaselineViolationLevel::None => "",
            BaselineViolationLevel::LocalVariance => " [yellow:LocalVariance]",
            BaselineViolationLevel::CompanyViolation => " [red:CompanyViolation]",
            BaselineViolationLevel::UpstreamRipple => " [cyan:UpstreamRipple]",
        };
        labels.push(format!(
            "  {glyph} {} ({}, τ={:.2}){scope_tag}",
            pt.label, pt.drift_label, pt.tau
        ));
    }

    let mut out = String::new();
    out.push_str("  Aligned to Theory (↑)\n");
    for (r, row) in grid.iter().enumerate() {
        let axis_label = match r {
            0 => "   1.0 │",
            3 => "   0.5 │",
            6 => "   0.0 │",
            _ => "       │",
        };
        let line: String = row.iter().collect();
        if r == 0 {
            out.push_str(&format!("{axis_label}  ★ Baseline (Repo + Company)\n"));
        } else {
            out.push_str(&format!("{axis_label}{line}\n"));
        }
    }
    out.push_str("       └──────────────────────────────────────────────────────►\n");
    out.push_str("         Internal / Leaf Edits            Boundary / Contract Edits\n");
    for label in labels {
        out.push_str(&label);
        out.push('\n');
    }
    out
}

/// Renders a compact Primitive Tension Card for the `t` tab and adjudication footer.
pub fn render_tension_card(card: &PrimitiveTensionCard, conflict_meta: &str) -> String {
    let filled = (card.drift_score.clamp(0.0, 1.0) * 10.0).round() as usize;
    let empty = 10usize.saturating_sub(filled);
    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(empty));
    let rule_note = card
        .violated_rule_label
        .as_deref()
        .map(|r| format!("  ({r})"))
        .unwrap_or_default();

    format!(
        "CONFLICT: {}  [{}]\n  Your Baseline Theory : \"{}\"\n  ├─ Agent A ──► {}\n  └─ Agent B ──► {}\n\n  Drift from Baseline:  {} {:.2}{}\n  [1] Snap to Baseline   [2] Fork Theory (Split Owner)   [3] Update Baseline   [p] Open Projection\n",
        card.contested_scope,
        conflict_meta,
        card.baseline_statement,
        card.agent_a_push,
        card.agent_b_push,
        bar,
        card.drift_score,
        rule_note
    )
}

/// Applies a single-keystroke adjudication action from the Primitive Tension Card
/// against the canonical [`IntentExecutionGraph`].
pub fn apply_tension_card_action(
    graph: &mut IntentExecutionGraph,
    card: &PrimitiveTensionCard,
    action: TensionCardAction,
    now_utc: u64,
) -> Result<TensionActionOutcome, ExocortexError> {
    match action {
        TensionCardAction::SnapToBaseline => Ok(TensionActionOutcome {
            action_label: "Snap to Baseline".to_string(),
            directive_constraint: Some(format!(
                "BLOCK further drifting edits on '{}' (baseline preserved).",
                card.contested_scope
            )),
            created_thesis_id: None,
            forked_artifact_id: None,
            opens_projection_viewer: false,
        }),
        TensionCardAction::ForkTheory {
            split_owner_intent_id,
        } => {
            let forked_id = format!("{}::fork::{}", card.contested_scope, split_owner_intent_id);
            let forked_artifact = ArtifactNode {
                artifact_id: forked_id.clone(),
                label: format!(
                    "{} (fork for {})",
                    card.contested_scope, split_owner_intent_id
                ),
                linked_intent_ids: vec![split_owner_intent_id],
                ..Default::default()
            };
            let delta = GraphDelta {
                upserted_artifacts: vec![forked_artifact],
                ..Default::default()
            };
            commit_graph_delta(graph, "tui_tension_card", now_utc, delta)?;
            Ok(TensionActionOutcome {
                action_label: "Fork Theory".to_string(),
                directive_constraint: None,
                created_thesis_id: None,
                forked_artifact_id: Some(forked_id),
                opens_projection_viewer: false,
            })
        }
        TensionCardAction::UpdateBaseline { rationale } => {
            let new_thesis_id = format!("thesis::rev::{}", now_utc);
            let new_thesis = ThesisNode {
                thesis_id: new_thesis_id.clone(),
                scope_id: card.contested_scope.clone(),
                statement: rationale,
                linked_artifact_ids: vec![card.contested_scope.clone()],
                baseline_scope: BaselineScope::Component,
                inherits_from_thesis_id: None,
                crystallization_score: 0.75,
                ..Default::default()
            };
            let delta = GraphDelta {
                upserted_theses: vec![new_thesis],
                ..Default::default()
            };
            commit_graph_delta(graph, "tui_tension_card", now_utc, delta)?;
            Ok(TensionActionOutcome {
                action_label: "Update Baseline".to_string(),
                directive_constraint: None,
                created_thesis_id: Some(new_thesis_id),
                forked_artifact_id: None,
                opens_projection_viewer: false,
            })
        }
        TensionCardAction::OpenProjection => Ok(TensionActionOutcome {
            action_label: "Open Projection".to_string(),
            directive_constraint: None,
            created_thesis_id: None,
            forked_artifact_id: None,
            opens_projection_viewer: true,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_exocortex::synthesize_tension_card;
    use symbiote_core::ChurnSignature;

    #[test]
    fn test_tension_card_adjudication_actions() {
        let mut graph = IntentExecutionGraph::default();
        let baseline = ThesisNode {
            thesis_id: "company_rule_3".to_string(),
            scope_id: "auth_core::session".to_string(),
            statement: "Stateless edge; session lives ONLY in token claims".to_string(),
            linked_artifact_ids: vec!["auth_core::session".to_string()],
            baseline_scope: BaselineScope::Company,
            ..Default::default()
        };
        commit_graph_delta(
            &mut graph,
            "test_setup",
            1_760_000_000,
            GraphDelta {
                upserted_theses: vec![baseline],
                ..Default::default()
            },
        )
        .expect("seed baseline thesis");

        let conflict = ChurnSignature::OscillatingConflict {
            conflicting_intent_a: "feat/sso".to_string(),
            conflicting_intent_b: "feat/audit".to_string(),
            contested_artifact_id: "auth_core::session".to_string(),
        };
        let card = synthesize_tension_card(
            &graph,
            &conflict,
            "Statefulness +0.72 — writes session_cache.rs",
            "Boundary -0.61 — reads DB in middleware",
            0.78,
        )
        .expect("synthesize tension card");

        assert_eq!(
            card.violation_level,
            BaselineViolationLevel::CompanyViolation
        );

        // [1] Snap to Baseline
        let snap = apply_tension_card_action(
            &mut graph,
            &card,
            TensionCardAction::SnapToBaseline,
            1_760_000_010,
        )
        .expect("snap to baseline");
        assert!(snap.directive_constraint.is_some());
        assert_eq!(graph.theses.len(), 1);

        // [2] Fork Theory
        let fork = apply_tension_card_action(
            &mut graph,
            &card,
            TensionCardAction::ForkTheory {
                split_owner_intent_id: "feat/audit".to_string(),
            },
            1_760_000_020,
        )
        .expect("fork theory");
        assert!(fork.forked_artifact_id.is_some());
        assert_eq!(graph.artifacts.len(), 1);

        // [3] Update Baseline
        let update = apply_tension_card_action(
            &mut graph,
            &card,
            TensionCardAction::UpdateBaseline {
                rationale: "Allow read-only edge cache for audit tokens".to_string(),
            },
            1_760_000_030,
        )
        .expect("update baseline");
        assert!(update.created_thesis_id.is_some());
        assert_eq!(graph.theses.len(), 2);
    }
}
