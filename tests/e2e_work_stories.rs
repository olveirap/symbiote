//! Deterministic, cross-platform E2E User Stories for Symbiote Engineering Governance.
//!
//! # Template for Adding Future User Stories
//! ```rust,ignore
//! #[test]
//! fn story_xx_descriptive_scenario_name() {
//!     let mut harness = WorkScenarioHarness::new(20.0);
//!     harness.register_project_scope("repo_example", &[]);
//!     harness.declare_intent("intent_x", "Example Goal", DomainId::Implementation, IntentLifecycleState::StrictContract);
//!     harness.register_artifact("art_x", "src/example.rs", ArtifactRole::InternalImplementation, Some("repo_example"), &["intent_x"]);
//!     harness.register_verification("ver_x", "cargo test example", "art_x");
//!     harness.advance_hours(1); // Advance VirtualClock deterministically (no wall clock / sleep)
//!     let directive = harness.tick(0.85);
//!     assert_eq!(directive.clearance_gate, ClearanceGate::Unrestricted);
//! }
//! ```

#[path = "common/work_harness.rs"]
mod work_harness;

use std::fs::{self, OpenOptions};

use mod_exocortex::{
    is_file_readonly, ActionKind, ActionVerdict, ClearanceGate, CrossProjectDriftKind,
    ExocortexConfig, ExocortexHost, McpRequest, McpResponse, WorkstationArenaDriver,
};
use symbiote_core::{
    AmbiguityKind, ArenaScope, ArtifactNode, ArtifactRole, ChurnSignature, DomainId, GraphDelta,
    IngestError, IntentExecutionGraph, IntentLifecycleState, InvariantStatus, ProjectScopeNode,
    SessionTrajectoryDelta, SourceTrustTier, VerificationStatus,
};
use work_harness::WorkScenarioHarness;

#[test]
fn story_01_spec_note_ingestion_reconciliation_and_idempotent_proof_trust() {
    let mut harness = WorkScenarioHarness::new(50.0);

    // 1. Initial LF save: 1 completed claim + 1 Candidate goal intent (must NOT trigger false bottleneck)
    let report_lf = harness
        .ingest_spec_or_note(
            "specs/auth_spec.md",
            "- [x] Implemented PKCE verifier check 45m\n- [ ] TODO Add token rotation\n",
        )
        .expect("initial note batch produces reconciliation report");
    assert_eq!(report_lf.emitted_signals.len(), 1);
    assert_eq!(harness.ledger.committed_claims().len(), 1);
    assert_eq!(
        harness.ledger.committed_claims()[0].trust_tier,
        SourceTrustTier::SubjectiveSelfReport
    );
    assert!(
        (harness.ledger.committed_claims()[0]
            .trust_tier
            .trust_multiplier()
            - 0.50)
            .abs()
            < 1e-6
    );
    assert!(harness
        .graph
        .intents
        .iter()
        .any(|i| matches!(i.lifecycle_state, IntentLifecycleState::Candidate { .. })));
    assert!(
        harness.graph.slice_bottleneck().is_none(),
        "Candidate intents must not trigger false BottleneckSlice alerts"
    );

    // 2. Re-saving exact same content with CRLF (\r\n) must not emit new envelopes or double-count
    harness.advance_secs(30);
    let report_crlf = harness.ingest_spec_or_note(
        "specs/auth_spec.md",
        "- [x] Implemented PKCE verifier check 45m\r\n- [ ] TODO Add token rotation\r\n",
    );
    assert!(
        report_crlf.is_none(),
        "CRLF vs LF re-save of identical Markdown must be a no-op"
    );
    assert_eq!(harness.ledger.committed_claims().len(), 1);

    // 3. Overlapping rewrite + vague line emits AmbiguityConflicts without inflating claims
    harness.advance_secs(60);
    let report_conflict = harness
        .ingest_spec_or_note(
            "specs/auth_spec.md",
            "- [x] Implemented PKCE verifier check 90m\r\n- Maybe worked on things\r\n",
        )
        .expect("rewritten note triggers reconciliation");
    assert!(
        report_conflict
            .ambiguity_conflicts
            .iter()
            .any(|c| c.conflict_kind == AmbiguityKind::PotentialDoubleCountEdit),
        "expected PotentialDoubleCountEdit conflict"
    );
    assert!(
        report_conflict
            .ambiguity_conflicts
            .iter()
            .any(|c| c.conflict_kind == AmbiguityKind::VagueDurationOrDomain),
        "expected VagueDurationOrDomain conflict"
    );
    assert_eq!(harness.ledger.committed_claims().len(), 1);

    // 4. Attaching valid AutomatedTestReceipt elevates SourceTrustTier to VerifiedObjectiveProof (tau = 1.00)
    harness.advance_secs(60);
    let ver_id = harness.graph.verifications[0].verification_id.clone();
    let proof_res = harness
        .run_verified_test_receipt(&ver_id, b"cargo test pkce_verifier -- ok")
        .expect("first AutomatedTestReceipt attaches cleanly");
    assert_eq!(proof_res.upgraded_claims.len(), 1);
    assert_eq!(
        harness.ledger.committed_claims()[0].trust_tier,
        SourceTrustTier::VerifiedObjectiveProof
    );
    assert!(
        (harness.ledger.committed_claims()[0]
            .trust_tier
            .trust_multiplier()
            - 1.00)
            .abs()
            < 1e-6
    );
    assert_eq!(
        harness.graph.verifications[0].status,
        VerificationStatus::Passing
    );

    // 5. Duplicate proof attachment is rejected idempotently without inflating counts
    harness.advance_secs(30);
    let dup_err = harness
        .run_verified_test_receipt(&ver_id, b"cargo test pkce_verifier -- ok")
        .expect_err("duplicate receipt must fail idempotently");
    assert_eq!(dup_err, IngestError::ProofAlreadySatisfied);
    assert_eq!(harness.ledger.committed_claims().len(), 1);
}

#[test]
fn story_02_multi_session_trajectory_and_churn_signatures() {
    // Part A: Healthy LeafRefinement elevates Theta > 0.80 with no bottleneck
    let mut leaf_harness = WorkScenarioHarness::new(25.0);
    leaf_harness.register_project_scope("repo_payments", &[]);
    leaf_harness.declare_invariant(
        "thesis_idempotency",
        "repo_payments",
        "Payment handlers preserve idempotent ledger entries",
        &["feat_1", "feat_2", "feat_3", "feat_4"],
        &["art_contract", "art_leaf"],
        0.50,
    );
    leaf_harness.register_artifact(
        "art_contract",
        "src/contracts/payment.rs",
        ArtifactRole::BoundaryContract,
        Some("repo_payments"),
        &["feat_1"],
    );
    leaf_harness.register_artifact(
        "art_leaf",
        "src/handlers/payment.rs",
        ArtifactRole::InternalImplementation,
        Some("repo_payments"),
        &["feat_1", "feat_2", "feat_3", "feat_4"],
    );
    leaf_harness.register_verification("ver_leaf", "cargo test payment", "art_leaf");

    for idx in 1..=4 {
        leaf_harness.advance_hours(1);
        leaf_harness.simulate_file_edits(
            &format!("sess_leaf_{idx}"),
            &format!("feat_{idx}"),
            &["art_leaf"],
            0.0,
            12.0,
            InvariantStatus::Verified,
            0.91,
        );
    }
    assert!(leaf_harness.graph.mean_crystallization_theta() > 0.80);
    assert_eq!(
        leaf_harness.graph.dominant_churn_signature(),
        ChurnSignature::LeafRefinement
    );
    assert!(leaf_harness.graph.slice_bottleneck().is_none());

    // Part B: OscillatingConflict (A -> B -> A) surfaces thesis conflict and clears on reconciliation
    let mut osc_harness = WorkScenarioHarness::new(50.0);
    osc_harness.register_project_scope("repo_core", &[]);
    osc_harness.declare_invariant(
        "thesis_session",
        "repo_core",
        "Session tokens stay stateless",
        &["intent_oauth", "intent_billing"],
        &["art_session"],
        0.60,
    );
    osc_harness.register_artifact(
        "art_session",
        "src/session.rs",
        ArtifactRole::BoundaryContract,
        Some("repo_core"),
        &["intent_oauth", "intent_billing"],
    );
    for (sid, iid) in [
        ("s1", "intent_oauth"),
        ("s2", "intent_billing"),
        ("s3", "intent_oauth"),
    ] {
        osc_harness.advance_hours(1);
        osc_harness.simulate_file_edits(
            sid,
            iid,
            &["art_session"],
            10.0,
            2.0,
            InvariantStatus::UnverifiedChurn,
            0.32,
        );
    }
    let osc_slice = osc_harness
        .graph
        .slice_bottleneck()
        .expect("OscillatingConflict surfaced");
    assert_eq!(
        osc_slice.churn_signature,
        ChurnSignature::OscillatingConflict {
            conflicting_intent_a: "intent_oauth".into(),
            conflicting_intent_b: "intent_billing".into(),
            contested_artifact_id: "art_session".into(),
        }
    );
    assert_eq!(
        osc_slice.implicated_thesis_id.as_deref(),
        Some("thesis_session")
    );

    // Part C: BoundaryShockwave across upstream contract + downstream scopes
    let mut shock_harness = WorkScenarioHarness::new(50.0);
    shock_harness.register_project_scope("repo_auth", &[]);
    shock_harness.register_project_scope("repo_web", &["art_token_contract"]);
    shock_harness.register_project_scope("repo_cli", &["art_token_contract"]);
    shock_harness.register_artifact(
        "art_token_contract",
        "proto/token.proto",
        ArtifactRole::BoundaryContract,
        Some("repo_auth"),
        &["intent_contract"],
    );
    shock_harness.register_artifact(
        "art_web",
        "web/token.ts",
        ArtifactRole::InternalImplementation,
        Some("repo_web"),
        &["intent_web"],
    );
    shock_harness.register_artifact(
        "art_cli",
        "cli/token.rs",
        ArtifactRole::InternalImplementation,
        Some("repo_cli"),
        &["intent_cli"],
    );
    shock_harness.simulate_file_edits(
        "s_up",
        "intent_contract",
        &["art_token_contract"],
        14.0,
        0.0,
        InvariantStatus::Verified,
        0.85,
    );
    shock_harness.advance_secs(120);
    shock_harness.simulate_file_edits(
        "s_web",
        "intent_web",
        &["art_web"],
        0.0,
        4.0,
        InvariantStatus::BrokenConstraint,
        0.15,
    );
    shock_harness.advance_secs(120);
    shock_harness.simulate_file_edits(
        "s_cli",
        "intent_cli",
        &["art_cli"],
        0.0,
        4.0,
        InvariantStatus::BrokenConstraint,
        0.15,
    );
    let shock_slice = shock_harness
        .graph
        .slice_bottleneck()
        .expect("BoundaryShockwave surfaced");
    assert_eq!(
        shock_slice.churn_signature,
        ChurnSignature::BoundaryShockwave {
            source_contract_id: "art_token_contract".into(),
            impacted_downstream_ids: vec!["art_web".into(), "art_cli".into()],
        }
    );

    // Part D: BlindDrift on unverified churn without ThesisNode
    let mut drift_harness = WorkScenarioHarness::new(10.0);
    drift_harness.declare_intent(
        "i_blind",
        "Uncharted Parser Rewrite",
        DomainId::Implementation,
        IntentLifecycleState::StrictContract,
    );
    drift_harness.register_artifact(
        "art_parser",
        "src/parser.rs",
        ArtifactRole::InternalImplementation,
        None,
        &["i_blind"],
    );
    drift_harness.register_verification("ver_parser", "cargo test parser", "art_parser");
    drift_harness.graph.record_artifact_activity(
        "art_parser",
        18.0,
        0.22,
        InvariantStatus::UnverifiedChurn,
        drift_harness.clock.now_utc,
    );
    let drift_slice = drift_harness
        .graph
        .slice_bottleneck()
        .expect("BlindDrift surfaced");
    assert_eq!(drift_slice.churn_signature, ChurnSignature::BlindDrift);
    assert!((drift_slice.thesis_crystallization_theta - 0.0).abs() < 1e-6);
    assert_eq!(
        drift_slice.broken_or_unrun_verification,
        "cargo test parser"
    );
}

#[test]
fn story_03_intra_project_divergence_cross_project_ripple_and_intent_drift() {
    // 1. Intra-project divergence injects conflict into Exocortex context & MCP lens
    let mut harness = WorkScenarioHarness::new(50.0);
    harness.register_project_scope("repo_auth", &[]);
    harness.declare_intent(
        "intent_low_latency",
        "Optimize Auth Latency",
        DomainId::Architecture,
        IntentLifecycleState::StrictContract,
    );
    harness.declare_intent(
        "intent_strict_audit",
        "Strict Audit Trail",
        DomainId::Architecture,
        IntentLifecycleState::StrictContract,
    );
    harness.declare_invariant(
        "thesis_auth_gateway",
        "repo_auth",
        "Auth gateway validates signatures synchronously in < 2ms",
        &["intent_low_latency", "intent_strict_audit"],
        &["art_gateway"],
        0.65,
    );
    harness.register_artifact(
        "art_gateway",
        "src/gateway.rs",
        ArtifactRole::BoundaryContract,
        Some("repo_auth"),
        &["intent_low_latency", "intent_strict_audit"],
    );

    for (sid, iid) in [
        ("s1", "intent_low_latency"),
        ("s2", "intent_strict_audit"),
        ("s3", "intent_low_latency"),
    ] {
        harness.advance_hours(1);
        harness.simulate_file_edits(
            sid,
            iid,
            &["art_gateway"],
            12.0,
            2.0,
            InvariantStatus::UnverifiedChurn,
            0.30,
        );
    }

    let dir = harness.tick(0.30);
    assert!(matches!(
        dir.clearance_gate,
        ClearanceGate::RequireTheoryReconciliation {
            conflict: ChurnSignature::OscillatingConflict { .. }
        }
    ));
    assert!(dir
        .projected_context_markdown
        .contains("OscillatingConflict"));
    assert!(dir
        .projected_context_markdown
        .contains("Auth gateway validates signatures synchronously"));

    let lens_on_disk =
        fs::read_to_string(harness.workspace_root().join(".symbiote/active_lens.md"))
            .expect("active_lens.md projected");
    assert!(lens_on_disk.contains("OscillatingConflict"));

    let theory_mcp = harness.host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_get_component_theory".into(),
            arguments: serde_json::json!({ "scope_id": "repo_auth" }),
        },
        &dir,
        &harness.graph,
    );
    match theory_mcp {
        McpResponse::ToolResult { is_error, content } => {
            assert!(!is_error);
            assert!(content["theses"].as_array().unwrap().len() == 1);
            assert!(content["churn_signature"]
                .get("OscillatingConflict")
                .is_some());
        }
        other => panic!("unexpected MCP response: {other:?}"),
    }

    // 2. Cross-project ripple: Project A contract mutation ripples into Project B & C
    let mut proj_a = IntentExecutionGraph::with_arena(
        "project_a_auth",
        ArenaScope::Repository,
        Some(DomainId::Architecture),
        50.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut proj_a,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "project_a_auth".into(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_shared_schema".into(),
                label: "shared/schema.proto".into(),
                role: ArtifactRole::BoundaryContract,
                scope_id: Some("project_a_auth".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    proj_a.record_session_delta(SessionTrajectoryDelta {
        session_id: "a_break".into(),
        timestamp_utc: harness.clock.now_utc,
        active_intent_id: "intent_a".into(),
        touched_artifact_ids: vec!["art_shared_schema".into()],
        boundary_churn: 15.0,
        leaf_churn: 0.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.85,
        ..Default::default()
    });

    let mut proj_b = IntentExecutionGraph::with_arena(
        "project_b_portal",
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        50.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut proj_b,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "project_b_portal".into(),
                upstream_contract_dependencies: vec!["art_shared_schema".into()],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_b_client".into(),
                label: "portal/auth_client.ts".into(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("project_b_portal".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    proj_b.record_session_delta(SessionTrajectoryDelta {
        session_id: "b_fail".into(),
        timestamp_utc: harness.clock.now_utc + 10,
        active_intent_id: "intent_b".into(),
        touched_artifact_ids: vec!["art_b_client".into()],
        boundary_churn: 0.0,
        leaf_churn: 5.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.15,
        ..Default::default()
    });

    let mut proj_c = IntentExecutionGraph::with_arena(
        "project_c_worker",
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        50.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut proj_c,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "project_c_worker".into(),
                upstream_contract_dependencies: vec!["art_shared_schema".into()],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_c_client".into(),
                label: "worker/auth_client.rs".into(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("project_c_worker".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    proj_c.record_session_delta(SessionTrajectoryDelta {
        session_id: "c_fail".into(),
        timestamp_utc: harness.clock.now_utc + 20,
        active_intent_id: "intent_c".into(),
        touched_artifact_ids: vec!["art_c_client".into()],
        boundary_churn: 0.0,
        leaf_churn: 5.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.15,
        ..Default::default()
    });

    let mut host_b = ExocortexHost::new(
        ExocortexConfig::default(),
        WorkstationArenaDriver::in_memory(),
    );
    host_b
        .federation
        .mount_repository("project_a_auth", "platform_cluster", proj_a);
    host_b
        .federation
        .mount_repository("project_b_portal", "platform_cluster", proj_b.clone());
    host_b
        .federation
        .mount_repository("project_c_worker", "platform_cluster", proj_c);

    let (dir_b, _) = host_b
        .tick_and_realize(harness.clock.now_utc + 30, &proj_b, 0.80, None)
        .expect("Project B tick with federation");
    let fed = host_b
        .last_federated_report
        .as_ref()
        .expect("federated report populated");
    assert!(fed
        .drift_warnings
        .iter()
        .any(|w| w.drift_kind == CrossProjectDriftKind::BoundaryShockwave));
    assert!(matches!(
        dir_b.clearance_gate,
        ClearanceGate::RequireTheoryReconciliation {
            conflict: ChurnSignature::BoundaryShockwave { .. }
        }
    ));
    assert!(dir_b
        .projected_context_markdown
        .contains("Drift Alert (BoundaryShockwave)"));

    // 3. Tangential AI agent proposal triggers intent drift / explicit scope check pause
    let mut drift_harness = WorkScenarioHarness::new(25.0);
    drift_harness.declare_intent(
        "intent_auth",
        "Harden Auth Service",
        DomainId::Architecture,
        IntentLifecycleState::StrictContract,
    );
    drift_harness.register_artifact(
        "art_auth",
        "src/auth.rs",
        ArtifactRole::InternalImplementation,
        None,
        &["intent_auth"],
    );
    drift_harness.register_artifact(
        "art_unrelated",
        "src/unrelated_theme.rs",
        ArtifactRole::InternalImplementation,
        None,
        &[],
    );
    drift_harness.tick(0.90);

    let tangential = drift_harness.propose_agent_action(
        "coding_agent",
        ActionKind::MutateArtifact,
        Some("art_unrelated"),
        None,
        10.0,
    );
    match tangential {
        ActionVerdict::AllowedWithFriction {
            socratic_warning, ..
        } => {
            assert!(socratic_warning.contains("Intent drift detected"));
        }
        other => panic!("expected AllowedWithFriction on tangential edit, got {other:?}"),
    }

    let oversized = drift_harness.propose_agent_action(
        "coding_agent",
        ActionKind::MutateArtifact,
        Some("art_unrelated"),
        None,
        30.0,
    );
    match oversized {
        ActionVerdict::Denied {
            required_verification,
            socratic_challenge,
            ..
        } => {
            assert_eq!(
                required_verification.as_deref(),
                Some("explicit_scope_check")
            );
            assert!(socratic_challenge.contains("Scope check"));
            assert!(socratic_challenge.contains("Intent drift detected"));
        }
        other => panic!("expected Denied scope check on oversized drift edit, got {other:?}"),
    }
}

#[test]
fn story_04_harness_interposition_file_locks_crash_recovery_and_leases() {
    let mut harness = WorkScenarioHarness::new(15.0);
    let impl_path = harness.create_workspace_file("src/engine.rs", "pub fn step() -> u32 { 1 }\n");
    let test_path =
        harness.create_workspace_file("tests/engine_test.rs", "#[test] fn smoke() {}\n");

    harness.register_project_scope("repo_engine", &[]);
    harness.declare_intent(
        "intent_engine",
        "Stabilize Core Engine",
        DomainId::Implementation,
        IntentLifecycleState::StrictContract,
    );
    harness.register_artifact(
        "art_engine",
        "src/engine.rs",
        ArtifactRole::InternalImplementation,
        Some("repo_engine"),
        &["intent_engine"],
    );
    harness.register_artifact(
        "art_engine_test",
        "tests/engine_test.rs",
        ArtifactRole::InternalImplementation,
        Some("repo_engine"),
        &["intent_engine"],
    );
    harness.register_verification("ver_engine", "cargo test engine", "art_engine");

    // 1. Repeated unverified edits trip RequireVerification and lock src/engine.rs read-only
    for idx in 1..=3 {
        harness.advance_secs(120);
        harness.simulate_file_edits(
            &format!("blind_{idx}"),
            "intent_engine",
            &["art_engine"],
            0.0,
            8.0,
            InvariantStatus::UnverifiedChurn,
            0.22,
        );
    }
    let gated_dir = harness.tick(0.22);
    assert!(matches!(
        gated_dir.clearance_gate,
        ClearanceGate::RequireVerification { .. }
    ));
    assert!(
        is_file_readonly(&impl_path).unwrap(),
        "implementation file must be read-only under RequireVerification"
    );
    assert!(
        OpenOptions::new().write(true).open(&impl_path).is_err(),
        "OS must reject writes to locked implementation file"
    );
    assert!(
        !is_file_readonly(&test_path).unwrap(),
        "test file must remain writable so agent can fix/add tests"
    );
    assert!(OpenOptions::new().write(true).open(&test_path).is_ok());

    let denied_edit = harness.propose_agent_action(
        "agent_alpha",
        ActionKind::MutateArtifact,
        Some("art_engine"),
        None,
        5.0,
    );
    assert!(matches!(denied_edit, ActionVerdict::Denied { .. }));

    // 2. Passing verification emits VerifiedObjectiveProof, clears gate, and restores write access
    harness.advance_secs(60);
    let proof_res = harness
        .run_verified_test_receipt("ver_engine", b"test result: ok. 4 passed")
        .expect("verification receipt accepted");
    assert_eq!(
        proof_res.elevation_signals[0].trust_tier,
        SourceTrustTier::VerifiedObjectiveProof
    );
    let clean_dir = harness.tick(0.92);
    assert_eq!(clean_dir.clearance_gate, ClearanceGate::Unrestricted);
    assert!(
        !is_file_readonly(&impl_path).unwrap(),
        "write permissions must be restored once verification passes"
    );

    // 3. Re-trip lock, simulate daemon crash, and verify recover_or_release_all_locks cleans up
    harness.advance_secs(60);
    harness.graph.artifacts[0].is_proof_satisfied = false;
    harness.graph.verifications[0].is_proof_satisfied = false;
    harness.graph.record_artifact_activity(
        "art_engine",
        24.0,
        0.20,
        InvariantStatus::UnverifiedChurn,
        harness.clock.now_utc,
    );
    mod_exocortex::commit_graph_delta(
        &mut harness.graph,
        "test",
        0,
        GraphDelta {
            verification_status_updates: vec![(
                "ver_engine".into(),
                VerificationStatus::Untested,
                harness.clock.now_utc,
            )],
            ..Default::default()
        },
    )
    .unwrap();
    let relocked = harness.tick(0.20);
    assert!(matches!(
        relocked.clearance_gate,
        ClearanceGate::RequireVerification { .. }
    ));
    assert!(is_file_readonly(&impl_path).unwrap());

    let recovered = harness.simulate_daemon_crash_and_recover();
    assert_eq!(recovered.len(), 1);
    assert!(!is_file_readonly(&impl_path).unwrap());
    assert!(!harness
        .workspace_root()
        .join(".symbiote/permission_lease.json")
        .exists());

    // Clear graph bottleneck so lease testing runs under Unrestricted clearance
    harness.advance_secs(60);
    harness
        .run_verified_test_receipt("ver_engine", b"test result: ok. post-crash")
        .unwrap();
    let unlocked_dir = harness.tick(0.90);
    assert_eq!(unlocked_dir.clearance_gate, ClearanceGate::Unrestricted);

    // 4. Multi-agent artifact lease prevents concurrent mutation on the same ArtifactNode
    harness
        .acquire_artifact_lease("art_engine", "agent_alpha", 300)
        .expect("agent_alpha acquires lease");
    assert!(
        harness
            .acquire_artifact_lease("art_engine", "agent_beta", 300)
            .is_err(),
        "agent_beta cannot steal active lease"
    );

    assert!(matches!(
        harness.propose_agent_action(
            "agent_alpha",
            ActionKind::MutateArtifact,
            Some("art_engine"),
            None,
            5.0
        ),
        ActionVerdict::Allowed { .. }
    ));
    assert!(matches!(
        harness.propose_agent_action(
            "agent_beta",
            ActionKind::MutateArtifact,
            Some("art_engine"),
            None,
            5.0
        ),
        ActionVerdict::Denied { .. }
    ));

    // VirtualClock advances past TTL -> agent_beta can now mutate cleanly
    harness.advance_secs(301);
    harness.tick(0.90);
    assert!(matches!(
        harness.propose_agent_action(
            "agent_beta",
            ActionKind::MutateArtifact,
            Some("art_engine"),
            None,
            5.0
        ),
        ActionVerdict::Allowed { .. }
    ));
}
