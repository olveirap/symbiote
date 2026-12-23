//! Bridge mapping normalized `mod_sensory_ingest::ProjectionComparisonReport` artifacts
//! into `IntentExecutionGraph` boundary contracts and reconciliation candidates.

use mod_sensory_ingest::{
    format_compact_projection_summary, ExtractorProvenance, ProjectionComparisonReport,
};
use symbiote_core::{
    ArtifactNode, ArtifactRole, IntentExecutionGraph, ThesisLifecycle, ThesisNode,
};

use crate::drivers::ExocortexError;

/// Summary returned after ingesting a `projections` comparison report into a graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionIngestOutcome {
    pub requires_theory_reconciliation: bool,
    pub breaking_count: usize,
    pub advisory_count: usize,
    pub compact_summary: String,
    pub viewer_artifact_path: Option<String>,
}

/// Ingests a normalized [`ProjectionComparisonReport`] into `graph`.
///
/// - `Pure` breaking boundary-contract deltas raise `contradiction_count = 1` and trigger
///   `requires_theory_reconciliation = true`.
/// - `Environmental` / `Observed` deltas are recorded as advisory (lower trust $\tau$).
pub fn ingest_projection_report_into_graph(
    graph: &mut IntentExecutionGraph,
    report: &ProjectionComparisonReport,
    now_utc: u64,
) -> Result<ProjectionIngestOutcome, ExocortexError> {
    let mut breaking_count = 0usize;
    let mut advisory_count = 0usize;
    let mut requires_theory_reconciliation = false;

    for delta in &report.deltas {
        let is_pure = delta.provenance == ExtractorProvenance::Pure;
        let is_boundary = delta.category.is_boundary_contract();
        let tau = delta.provenance.trust_tau();

        if delta.breaking && is_boundary {
            breaking_count += 1;
            if is_pure {
                requires_theory_reconciliation = true;
            }
            let art_path = delta
                .artifact_path
                .clone()
                .unwrap_or_else(|| format!("projections:{}", delta.category.short_label()));
            let art_id = format!("proj:{art_path}");
            let scope_id = delta
                .scope_id
                .clone()
                .unwrap_or_else(|| format!("proj_scope:{}", delta.category.short_label()));

            if let Some(existing) = graph.artifacts.iter_mut().find(|a| a.artifact_id == art_id) {
                existing.role = ArtifactRole::BoundaryContract;
                existing.accumulated_churn = (existing.accumulated_churn + 10.0 * tau).min(1_000.0);
                existing.last_touched_at = now_utc;
            } else {
                graph.artifacts.push(ArtifactNode {
                    artifact_id: art_id.clone(),
                    label: art_path.clone(),
                    role: ArtifactRole::BoundaryContract,
                    scope_id: Some(scope_id.clone()),
                    accumulated_churn: 10.0 * tau,
                    mean_convergence_eta: if is_pure { 0.40 } else { 0.70 },
                    last_touched_at: now_utc,
                    ..Default::default()
                });
            }

            let thesis_id = format!(
                "thesis:proj:{}",
                if delta.delta_id.is_empty() {
                    &art_path
                } else {
                    &delta.delta_id
                }
            );
            if !graph.theses.iter().any(|t| t.thesis_id == thesis_id) {
                graph.theses.push(ThesisNode {
                    thesis_id,
                    scope_id,
                    statement: format!("[{}] {}", delta.category.short_label(), delta.summary),
                    linked_artifact_ids: vec![art_id],
                    contradiction_count: u32::from(is_pure),
                    crystallization_score: if is_pure { 0.35 } else { 0.65 },
                    lifecycle: ThesisLifecycle::Provisional,
                    revision: 1,
                    supporting_session_ids: vec!["projections".to_string()],
                    verification_receipt_hashes: Vec::new(),
                    previous_statements: Vec::new(),
                    ..Default::default()
                });
            }
        } else {
            advisory_count += 1;
        }
    }

    Ok(ProjectionIngestOutcome {
        requires_theory_reconciliation,
        breaking_count,
        advisory_count,
        compact_summary: format_compact_projection_summary(report),
        viewer_artifact_path: report.viewer_artifact_path.clone(),
    })
}
