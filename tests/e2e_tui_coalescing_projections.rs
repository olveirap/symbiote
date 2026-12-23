//! End-to-end tests for:
//! 1. Local IPC snapshot & adjudication flows (`symbioted` <-> TUI).
//! 2. Multi-session theory coalescing (`provisional -> accept/edit/discard`, oscillation, ripple).
//! 3. `githubnext/projections` adapter parsing, gate tripping, and offline fallback.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use mod_exocortex::{
    save_project_graph_bin, ClearanceGate, CoalescingAction, FederatedConsensusEngine,
    GateResolutionAction, IpcClient, IpcHandler, IpcRequest, IpcResponse, IpcServer,
};
use mod_sensory_ingest::SessionEventCoalescer;
use symbiote_core::{
    ArenaScope, ArtifactNode, ArtifactRole, ChurnSignature, IntentExecutionGraph, InvariantStatus,
    ProjectScopeNode, SourceTrustTier, TelemetryEventType, TelemetrySignal, ThesisLifecycle,
    VerificationStatus,
};
use tempfile::TempDir;

#[test]
fn e2e_ipc_snapshot_adjudication_and_receipt_flow() {
    let tmp = TempDir::new().unwrap();
    let ws = tmp.path().to_path_buf();
    #[cfg(unix)]
    let endpoint = format!(
        "/tmp/sb-e2e-{}.sock",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    #[cfg(windows)]
    let endpoint = format!("symbiote-e2e-{}", uuid::Uuid::new_v4().simple());

    let mut graph = IntentExecutionGraph::new(10.0);
    graph.artifacts.push(ArtifactNode {
        artifact_id: "art:auth".into(),
        label: "src/auth.rs".into(),
        role: ArtifactRole::BoundaryContract,
        scope_id: Some("auth".into()),
        accumulated_churn: 25.0,
        mean_convergence_eta: 0.30,
        ..Default::default()
    });
    save_project_graph_bin(&graph, &ws.join(".symbiote").join("project_graph.bin")).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let mut server = IpcServer::bind(endpoint.clone(), ws.clone()).unwrap();
    let handle = std::thread::spawn(move || {
        let _ = server.serve_until(stop_srv);
    });

    let client = IpcClient::new(endpoint);
    let snap = match client.send(&IpcRequest::GetSnapshot).unwrap() {
        IpcResponse::Snapshot(s) => s,
        other => panic!("expected Snapshot, got {other:?}"),
    };
    assert_eq!(snap.theses.len(), 0);

    // Override with blank rationale must be rejected
    let err = client
        .send(&IpcRequest::ResolveGate {
            action: GateResolutionAction::OverrideWithRationale {
                rationale: "".into(),
            },
        })
        .unwrap();
    assert!(matches!(err, IpcResponse::Error { .. }));

    // Trigger verify clears churn
    let ack = client
        .send(&IpcRequest::TriggerVerify {
            verification_id: None,
        })
        .unwrap();
    assert!(matches!(ack, IpcResponse::Ack { .. }));

    // End-of-session receipt includes a continuity URI
    let receipt = match client.send(&IpcRequest::CloseSessionReceipt).unwrap() {
        IpcResponse::Receipt(r) => r,
        other => panic!("expected Receipt, got {other:?}"),
    };
    assert!(receipt.continuity_uri.is_some());

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();
}

#[test]
fn e2e_multi_session_coalescing_accept_conflict_and_ripple() {
    let mut engine = FederatedConsensusEngine::new();
    let repo = IntentExecutionGraph::with_arena("repo_auth", ArenaScope::Repository, None, 15.0);
    engine.mount_repository("repo_auth", "project_platform", repo);

    let s1_sig = TelemetrySignal {
        signal_id: "sig1".into(),
        source_id: "art:jwt".into(),
        event_type: TelemetryEventType::ArtifactCommitted,
        timestamp: 1_000,
        raw_magnitude: 10.0,
        convergence_ratio: 0.85,
        trust_tier: SourceTrustTier::VerifiedObjectiveProof,
        invariant_status: InvariantStatus::Verified,
        semantic_classification: None,
    };
    let s1_delta = SessionEventCoalescer::coalesce(
        "sess_1",
        "intent_a",
        &[s1_sig.clone(), s1_sig], // burst dup coalesced
        vec!["sha256:aaa".into()],
        1_000,
        |p| p == "art:jwt",
    );
    assert!((s1_delta.boundary_churn - 10.0).abs() < 1e-4);

    let s2_sig = TelemetrySignal {
        signal_id: "sig2".into(),
        source_id: "art:jwt".into(),
        event_type: TelemetryEventType::ArtifactCommitted,
        timestamp: 2_000,
        raw_magnitude: 12.0,
        convergence_ratio: 0.90,
        trust_tier: SourceTrustTier::VerifiedObjectiveProof,
        invariant_status: InvariantStatus::Verified,
        semantic_classification: None,
    };
    let s2_delta = SessionEventCoalescer::coalesce(
        "sess_2",
        "intent_a",
        &[s2_sig],
        vec!["sha256:bbb".into()],
        2_000,
        |p| p == "art:jwt",
    );

    let mut sess1_graph =
        IntentExecutionGraph::with_arena("sess_1", ArenaScope::Session, None, 15.0);
    sess1_graph.record_session_delta(s1_delta);
    engine.mount_session("sess_1", "repo_auth", sess1_graph);

    let mut sess2_graph =
        IntentExecutionGraph::with_arena("sess_2", ArenaScope::Session, None, 15.0);
    sess2_graph.record_session_delta(s2_delta);
    engine.mount_session("sess_2", "repo_auth", sess2_graph);

    let candidates = engine.coalesce_mounted_sessions(2_500);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].supporting_session_ids.len(), 2);

    // Direct graph lifecycle verification: provisional -> accept (raises Theta) & ripple ack
    let mut g = IntentExecutionGraph::new(15.0);
    g.scopes.push(ProjectScopeNode {
        scope_id: "billing".into(),
        upstream_contract_dependencies: vec!["auth".into()],
    });
    g.artifacts.push(ArtifactNode {
        artifact_id: "art:jwt".into(),
        label: "src/jwt.rs".into(),
        role: ArtifactRole::BoundaryContract,
        scope_id: Some("auth".into()),
        accumulated_churn: 20.0,
        ..Default::default()
    });
    g.record_session_delta(symbiote_core::SessionTrajectoryDelta {
        session_id: "sess_1".into(),
        timestamp_utc: 100,
        active_intent_id: "intent_a".into(),
        touched_artifact_ids: vec!["art:jwt".into()],
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.85,
        ..Default::default()
    });
    g.record_session_delta(symbiote_core::SessionTrajectoryDelta {
        session_id: "sess_2".into(),
        timestamp_utc: 200,
        active_intent_id: "intent_b".into(),
        touched_artifact_ids: vec!["art:jwt".into()],
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.80,
        ..Default::default()
    });
    g.record_session_delta(symbiote_core::SessionTrajectoryDelta {
        session_id: "sess_3".into(),
        timestamp_utc: 300,
        active_intent_id: "intent_a".into(),
        touched_artifact_ids: vec!["art:jwt".into()],
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.88,
        ..Default::default()
    });

    let emitted = g.coalesce_provisional_theses(400);
    assert_eq!(emitted.len(), 1);
    let tid = emitted[0].thesis_id.clone();
    assert!(g.accept_provisional_thesis(&tid, Some("JWT rotation invariant".into()), 500));
    let accepted = g.theses.iter().find(|t| t.thesis_id == tid).unwrap();
    assert_eq!(accepted.lifecycle, ThesisLifecycle::Crystallized);
    assert!(accepted.crystallization_score >= 0.80);

    let conflicts = g.detect_oscillating_conflict_pairs();
    assert_eq!(conflicts.len(), 1);

    // Simulate unverified upstream contract change triggering a downstream ripple
    g.artifacts[0].accumulated_churn = 20.0;
    let ripples = g.compute_boundary_ripple_queue();
    assert_eq!(ripples.len(), 1);
    g.update_ripple_state("billing", false, true);
    assert!(g.compute_boundary_ripple_queue()[0].acknowledged);
}

#[test]
fn e2e_projections_adapter_gates_breaking_pure_diff_and_falls_back_offline() {
    let tmp = TempDir::new().unwrap();
    let ws = tmp.path().to_path_buf();

    // 1. Missing artifact -> clean offline fallback
    let mut handler = IpcHandler::new(ws.clone());
    let snap_clean = match handler.handle_request(IpcRequest::GetSnapshot) {
        IpcResponse::Snapshot(s) => s,
        other => panic!("expected Snapshot, got {other:?}"),
    };
    assert!(snap_clean.projections_summary.is_none());

    // 2. Present pure breaking API diff -> RequireTheoryReconciliation(BoundaryShockwave)
    let proj_dir = ws.join(".projections");
    fs::create_dir_all(&proj_dir).unwrap();
    fs::write(
        proj_dir.join("comparison.json"),
        r#"{
            "schema_version": "1.0",
            "cli_version": "0.1.0",
            "generated_at_utc": 1760000000,
            "viewer_artifact_path": ".projections/index.html",
            "deltas": [
                { "delta_id": "d_api", "category": "api", "provenance": "pure", "breaking": true, "summary": "removed /v1/token" },
                { "delta_id": "d_obs", "category": "schema", "provenance": "observed", "breaking": false, "summary": "added audit column" }
            ]
        }"#,
    )
    .unwrap();

    let snap_proj = match handler.handle_request(IpcRequest::GetSnapshot) {
        IpcResponse::Snapshot(s) => s,
        other => panic!("expected Snapshot, got {other:?}"),
    };
    assert_eq!(
        snap_proj.projections_summary.as_ref().unwrap().compact_line,
        "proj: api -1 breaking, +1 schema"
    );
    assert!(matches!(
        snap_proj.directive.clearance_gate,
        ClearanceGate::RequireTheoryReconciliation {
            conflict: ChurnSignature::BoundaryShockwave { .. }
        }
    ));

    // Confirm DiscardDraft rejects non-existent thesis cleanly
    let discard_res = handler.handle_request(IpcRequest::AdjudicateCoalescing {
        action: CoalescingAction::DiscardDraft {
            thesis_id: "missing".into(),
        },
    });
    assert!(matches!(discard_res, IpcResponse::Error { .. }));

    let _ = VerificationStatus::Passing;
}
