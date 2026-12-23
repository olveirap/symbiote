use mod_exocortex::{
    commit_graph_delta, project_agent_delta, project_agent_delta_with_profile, ClearanceGate,
    ExocortexKernel, ProjectionSummary, TheoryProjectionSidecar,
};
use std::time::Instant;
use symbiote_core::{
    BaselineScope, BaselineViolationLevel, GraphDelta, IntentExecutionGraph, InvariantStatus,
    SessionTrajectoryDelta, ThesisNode,
};
use symbiote_semantic_provider::SemanticRuntimeProfile;

fn company_thesis(thesis_id: &str, artifact_id: &str, statement: &str) -> ThesisNode {
    ThesisNode {
        thesis_id: thesis_id.to_string(),
        scope_id: "auth_core".to_string(),
        statement: statement.to_string(),
        linked_artifact_ids: vec![artifact_id.to_string()],
        baseline_scope: BaselineScope::Company,
        inherits_from_thesis_id: None,
        ..Default::default()
    }
}

#[test]
fn test_sidecar_disposable_rebuild() {
    let mut graph = IntentExecutionGraph::default();
    let thesis = company_thesis(
        "company_rule_3",
        "auth_core::session",
        "Stateless edge; session lives ONLY in token claims",
    );
    commit_graph_delta(
        &mut graph,
        "test_harness",
        1_760_000_000,
        GraphDelta {
            upserted_theses: vec![thesis.clone()],
            ..Default::default()
        },
    )
    .expect("commit thesis");

    let digest_before = graph.canonical_symbolic_digest();
    let theses_before = graph.theses.clone();

    let deltas = vec![SessionTrajectoryDelta {
        session_id: "sess-a1".to_string(),
        timestamp_utc: 1_760_000_010,
        active_intent_id: "feat/sso".to_string(),
        touched_artifact_ids: vec!["auth_core::session".to_string()],
        boundary_churn: 2.0,
        leaf_churn: 8.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.90,
        ..Default::default()
    }];

    let mut sidecar = TheoryProjectionSidecar::new("heuristic-v1");
    sidecar.project_and_cache(&graph.theses, &deltas[0], None, 1_760_000_010);
    assert!(sidecar.contains_version("heuristic-v1"));
    assert_eq!(sidecar.cached_entries(), 1);

    let rebuilt =
        sidecar.clear_and_rebuild("heuristic-v2", &graph.theses, &deltas, 1_760_000_020);
    assert_eq!(rebuilt.len(), 1);
    assert_eq!(rebuilt[0].model_version, "heuristic-v2");
    assert!(!sidecar.contains_version("heuristic-v1"));
    assert!(sidecar.contains_version("heuristic-v2"));
    assert!(sidecar.get("sess-a1").is_some());

    // Canonical graph state and hashes remain strictly untouched.
    assert_eq!(graph.canonical_symbolic_digest(), digest_before);
    assert_eq!(graph.theses, theses_before);
}

#[test]
fn test_company_baseline_violation_escalation() {
    let mut graph = IntentExecutionGraph::default();
    let thesis = company_thesis(
        "company_rule_3",
        "auth_core::session",
        "No DB in Edge middleware",
    );
    commit_graph_delta(
        &mut graph,
        "test_harness",
        1_760_000_000,
        GraphDelta {
            upserted_theses: vec![thesis],
            ..Default::default()
        },
    )
    .expect("commit thesis");

    let delta = SessionTrajectoryDelta {
        session_id: "sess-conflict".to_string(),
        timestamp_utc: 1_760_000_100,
        active_intent_id: "feat/audit".to_string(),
        touched_artifact_ids: vec!["auth_core::session".to_string()],
        boundary_churn: 12.0,
        leaf_churn: 4.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.25,
        ..Default::default()
    };
    graph.trajectory_history.push(delta.clone());

    let energy = project_agent_delta(&graph.theses, &delta, None, 1_760_000_100);
    assert_eq!(
        energy.violation_level,
        BaselineViolationLevel::CompanyViolation
    );

    let mut kernel = ExocortexKernel::default();
    let directive = kernel.compute_directive(1_760_000_100, &graph, 0.80, None);
    assert!(
        matches!(
            directive.clearance_gate,
            ClearanceGate::RequireTheoryReconciliation { .. }
        ),
        "expected RequireTheoryReconciliation, got {:?}",
        directive.clearance_gate
    );
}

#[test]
fn test_heuristic_only_projection_fallback() {
    let baseline = vec![ThesisNode {
        thesis_id: "repo_arch".to_string(),
        scope_id: "core".to_string(),
        statement: "Pure leaf refinements preserve contracts".to_string(),
        linked_artifact_ids: vec!["core::parser".to_string()],
        baseline_scope: BaselineScope::Component,
        ..Default::default()
    }];
    let delta = SessionTrajectoryDelta {
        session_id: "sess-leaf".to_string(),
        timestamp_utc: 1_760_000_200,
        active_intent_id: "feat/cleanup".to_string(),
        touched_artifact_ids: vec!["core::parser".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 10.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.95,
        ..Default::default()
    };
    let summary = ProjectionSummary {
        boundary_to_leaf_ratio: 0.1,
        verification_pass_rate: 1.0,
        coupling_delta: 0.0,
        shared_contract_touches: 0,
    };

    let start = Instant::now();
    let energy = project_agent_delta_with_profile(
        &baseline,
        &delta,
        Some(&summary),
        &SemanticRuntimeProfile::HeuristicOnly,
        "heuristic-v1",
        1_760_000_200,
    );
    let elapsed = start.elapsed();

    assert!(
        elapsed.as_millis() < 2,
        "HeuristicOnly projection exceeded 2ms budget: {:?}",
        elapsed
    );
    assert_eq!(energy.violation_level, BaselineViolationLevel::None);
    assert!((0.0..=1.0).contains(&energy.alignment_score));
    assert!((0.0..=1.0).contains(&energy.boundary_stability));
    assert!(energy.boundary_stability >= 0.89);
}
