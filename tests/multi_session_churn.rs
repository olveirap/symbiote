use mod_exocortex::{ExocortexConfig, ExocortexHost, WorkstationArenaDriver};
use symbiote_core::{
    ArtifactNode, DomainId, IntentExecutionGraph, IntentLifecycleState, IntentNode,
    VerificationNode, VerificationStatus,
};

#[test]
fn multi_session_churn_triggers_bottleneck_directive() {
    let mut graph = IntentExecutionGraph::new(15.0);
    graph.intents.push(IntentNode {
        intent_id: "intent_work_refactor".to_string(),
        label: "Stabilize Core Pipeline".to_string(),
        domain_slot: DomainId::Architecture,
        lifecycle_state: IntentLifecycleState::StrictContract,
        deadline_window_active: true,
        ..Default::default()
    });
    graph.artifacts.push(ArtifactNode {
        artifact_id: "artifact_pipeline_rs".to_string(),
        label: "src/pipeline.rs".to_string(),
        linked_intent_ids: vec!["intent_work_refactor".to_string()],
        accumulated_churn: 42.0,
        mean_convergence_eta: 0.22,
        last_touched_at: 1_700_000_000,
        ..Default::default()
    });
    graph.verifications.push(VerificationNode {
        verification_id: "verify_unit_tests".to_string(),
        label: "cargo test".to_string(),
        linked_artifact_id: "artifact_pipeline_rs".to_string(),
        status: VerificationStatus::Untested,
        last_run_at: 0,
        ..Default::default()
    });

    let mut host = ExocortexHost::new(
        ExocortexConfig::default(),
        WorkstationArenaDriver::in_memory(),
    );
    let (directive, receipts) = host
        .tick_and_realize(1_700_000_100, &graph, 0.22, None)
        .expect("tick_and_realize must succeed");

    assert_eq!(receipts.len(), 1);
    assert!(
        directive.active_bottleneck.is_some(),
        "High churn with untested verification must surface active bottleneck"
    );
}
