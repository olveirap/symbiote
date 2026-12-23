use std::fs;
use std::time::Instant;

use mod_exocortex::{
    commit_graph_delta, ActionKind, ActionVerdict, ClearanceGate, ExocortexConfig, ExocortexHost,
    McpRequest, OperatingMode, SymbioteLeaseView, WorkstationArenaDriver,
};
use mod_sensory_ingest::DailyClaimLedger;
use symbiote_core::{
    ArtifactNode, ArtifactRole, ChurnSignature, DomainId, GraphDelta, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, InvariantStatus, MirrorState, PostureAxis, ProjectScopeNode,
    SessionTrajectoryDelta, TelemetryEventType, ThesisNode, VerificationNode, VerificationStatus,
};
use uuid::Uuid;

fn build_bottleneck_graph() -> IntentExecutionGraph {
    let mut graph = IntentExecutionGraph::new(15.0);
    graph.intents.push(IntentNode {
        intent_id: "intent_exocortex".to_string(),
        label: "Ship Exocortex Manifold".to_string(),
        domain_slot: DomainId::Architecture,
        lifecycle_state: IntentLifecycleState::StrictContract,
        deadline_window_active: true,
        ..Default::default()
    });
    graph.artifacts.push(ArtifactNode {
        artifact_id: "artifact_auth_rs".to_string(),
        label: "artifact_auth_rs".to_string(),
        linked_intent_ids: vec!["intent_exocortex".to_string()],
        accumulated_churn: 30.0,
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
fn end_to_end_standalone_atomic_projection_and_regeneration() {
    let temp_dir = std::env::temp_dir().join(format!("exocortex_test_{}", Uuid::new_v4()));
    let lens_path = temp_dir.join(".symbiote").join("active_lens.md");

    let mut host = ExocortexHost::new(
        ExocortexConfig::default(),
        WorkstationArenaDriver::with_lens_path(lens_path.clone()),
    );
    let graph = build_bottleneck_graph();

    let (directive, receipts) = host
        .tick_and_realize(1_700_000_100, &graph, 0.25, None)
        .unwrap();
    assert_eq!(directive.operating_mode, OperatingMode::StandaloneGraphOnly);
    assert_eq!(receipts.len(), 1);
    assert!(lens_path.exists());

    // Failure Mode 2: rogue agent deletes projected file; next tick regenerates it
    fs::remove_file(&lens_path).unwrap();
    assert!(!lens_path.exists());
    host.tick_and_realize(1_700_000_105, &graph, 0.25, None)
        .unwrap();
    assert!(lens_path.exists());
    let contents = fs::read_to_string(&lens_path).unwrap();
    assert!(contents.contains("verify_cargo_test"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn end_to_end_symbiotic_recovery_halt_and_workstation_rehydration() {
    let mut host = ExocortexHost::default();
    let mut graph = build_bottleneck_graph();
    let mut ledger = DailyClaimLedger::default();

    let view = SymbioteLeaseView {
        lease_timestamp_utc: 2_000,
        ttl_seconds: 60,
        mirror_state: MirrorState::RecoveryHalt,
        dominant_posture: PostureAxis::Preservation,
        strain_score: 0.93,
        active_strict_focus: None,
    };

    let (directive, _) = host
        .tick_and_realize(2_010, &graph, 0.80, Some(&view))
        .unwrap();
    assert_eq!(directive.operating_mode, OperatingMode::SymbioticPaired);
    assert_eq!(directive.clearance_gate, ClearanceGate::ReadOnlyHalt);

    // Workstation verification proof rehydrates through Mod-01 ProofVerifier and clears Graph C bottleneck
    host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_record_verification".to_string(),
            arguments: serde_json::json!({
                "verification_id": "verify_cargo_test",
                "passed": true,
                "content_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
                "now_utc": 2_015
            }),
        },
        &directive,
        &graph,
    );
    let signals = host
        .flush_to_mod01(2_015, &mut graph, &mut ledger)
        .expect("verification proof accepted by Mod-01 ProofVerifier");
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].timestamp, 2_015);
    assert!(signals[0].raw_magnitude > 0.0);
    assert_eq!(graph.verifications[0].status, VerificationStatus::Passing);
    assert!(graph.slice_bottleneck().is_none());

    // Lease expiry at 2_065 -> Seamless fallback to StandaloneGraphOnly
    let (expired_dir, _) = host
        .tick_and_realize(2_065, &graph, 0.80, Some(&view))
        .unwrap();
    assert_eq!(
        expired_dir.operating_mode,
        OperatingMode::StandaloneGraphOnly
    );
    assert_eq!(expired_dir.clearance_gate, ClearanceGate::Unrestricted);

    let report = host
        .inspection_report()
        .expect("inspection report available");
    assert_eq!(report.drivers.len(), 1);
}

#[test]
fn end_to_end_mcp_verification_proof_clears_bottleneck_in_mod01() {
    let mut host = ExocortexHost::default();
    let mut graph = build_bottleneck_graph();
    let mut ledger = DailyClaimLedger::default();

    let (directive, _) = host
        .tick_and_realize(1_700_000_200, &graph, 0.25, None)
        .unwrap();
    assert!(matches!(
        directive.clearance_gate,
        ClearanceGate::RequireVerification { .. }
    ));

    // Failing test run emits Abort signal and keeps VerificationNode Untested
    host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_record_verification".to_string(),
            arguments: serde_json::json!({
                "verification_id": "verify_cargo_test",
                "passed": false,
                "now_utc": 1_700_000_210
            }),
        },
        &directive,
        &graph,
    );
    let fail_signals = host
        .flush_to_mod01(1_700_000_210, &mut graph, &mut ledger)
        .unwrap();
    assert_eq!(fail_signals.len(), 1);
    assert_eq!(
        fail_signals[0].event_type,
        TelemetryEventType::SessionAborted
    );
    assert_eq!(
        fail_signals[0].invariant_status,
        symbiote_core::InvariantStatus::BrokenConstraint
    );
    assert!(fail_signals[0].convergence_ratio < 0.1);
    assert_eq!(graph.verifications[0].status, VerificationStatus::Untested);

    // Passing test run emits non-zero proof that ProofVerifier upgrades to Passing
    host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_record_verification".to_string(),
            arguments: serde_json::json!({
                "verification_id": "verify_cargo_test",
                "passed": true,
                "content_sha256": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
                "now_utc": 1_700_000_220
            }),
        },
        &directive,
        &graph,
    );
    let pass_signals = host
        .flush_to_mod01(1_700_000_220, &mut graph, &mut ledger)
        .expect("MCP verification proof must be accepted by Mod-01 ProofVerifier");
    assert_eq!(pass_signals.len(), 1);
    assert!(pass_signals[0].raw_magnitude > 0.0);
    assert_eq!(graph.verifications[0].status, VerificationStatus::Passing);

    let (next_dir, _) = host
        .tick_and_realize(1_700_000_225, &graph, 0.85, None)
        .unwrap();
    assert_eq!(next_dir.clearance_gate, ClearanceGate::Unrestricted);
}

#[test]
fn evaluate_proposal_latency_under_two_milliseconds() {
    let mut host = ExocortexHost::default();
    let graph = build_bottleneck_graph();
    let (directive, _) = host.tick_and_realize(100, &graph, 0.25, None).unwrap();

    let proposal = mod_exocortex::ActorActionProposal {
        proposal_id: Uuid::new_v4(),
        actor_id: "claude_code_mcp".to_string(),
        action_kind: ActionKind::MutateArtifact,
        target_artifact_id: Some("artifact_auth_rs".to_string()),
        target_verification_id: None,
        estimated_magnitude: 20.0,
    };

    let start = Instant::now();
    for _ in 0..1000 {
        let _ = host.kernel.evaluate_proposal(&proposal, &directive, &graph);
    }
    let elapsed = start.elapsed();
    let avg_micros = elapsed.as_micros() / 1000;
    assert!(
        avg_micros < 2000,
        "evaluate_proposal average latency too high: {avg_micros} us"
    );
}

#[test]
fn test_multi_session_oscillating_feature_conflict() {
    let mut graph = IntentExecutionGraph::new(50.0);
    commit_graph_delta(
        &mut graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_core_api".to_string(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_session_state".to_string(),
                scope_id: "repo_core_api".to_string(),
                statement: "Session claims remain immutable across OAuth and Billing passes"
                    .to_string(),
                linked_intent_ids: vec!["intent_oauth".to_string(), "intent_billing".to_string()],
                linked_artifact_ids: vec!["artifact_session_rs".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_intents: vec![
                IntentNode {
                    intent_id: "intent_oauth".to_string(),
                    label: "OAuth Session Binding".to_string(),
                    domain_slot: DomainId::Architecture,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                },
                IntentNode {
                    intent_id: "intent_billing".to_string(),
                    label: "Billing Entitlement Sync".to_string(),
                    domain_slot: DomainId::Implementation,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                },
            ],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "artifact_session_rs".to_string(),
                label: "src/session.rs".to_string(),
                linked_intent_ids: vec!["intent_oauth".to_string(), "intent_billing".to_string()],
                role: ArtifactRole::BoundaryContract,
                scope_id: Some("repo_core_api".to_string()),
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_session_contract".to_string(),
                label: "cargo test session_contract".to_string(),
                linked_artifact_id: "artifact_session_rs".to_string(),
                status: VerificationStatus::Untested,
                last_run_at: 0,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();

    // Simulate alternating sessions A -> B -> A with boundary churn
    for (sess_id, intent_id, ts) in [
        ("sess_1", "intent_oauth", 1_000u64),
        ("sess_2", "intent_billing", 1_100),
        ("sess_3", "intent_oauth", 1_200),
    ] {
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: sess_id.to_string(),
            timestamp_utc: ts,
            active_intent_id: intent_id.to_string(),
            touched_artifact_ids: vec!["artifact_session_rs".to_string()],
            boundary_churn: 12.0,
            leaf_churn: 2.0,
            verification_outcome: InvariantStatus::UnverifiedChurn,
            session_eta: 0.30,
            ..Default::default()
        });
    }

    let slice = graph
        .slice_bottleneck()
        .expect("OscillatingConflict must be surfaced");
    assert_eq!(
        slice.churn_signature,
        ChurnSignature::OscillatingConflict {
            conflicting_intent_a: "intent_oauth".to_string(),
            conflicting_intent_b: "intent_billing".to_string(),
            contested_artifact_id: "artifact_session_rs".to_string(),
        }
    );

    let mut kernel = mod_exocortex::ExocortexKernel::default();
    let directive = kernel.compute_directive(1_210, &graph, 0.30, None);
    assert!(matches!(
        directive.clearance_gate,
        ClearanceGate::RequireTheoryReconciliation {
            conflict: ChurnSignature::OscillatingConflict { .. }
        }
    ));

    // 4th blind implementation edit must be Denied
    let fourth_edit = mod_exocortex::ActorActionProposal {
        proposal_id: Uuid::new_v4(),
        actor_id: "pi_coding_agent".to_string(),
        action_kind: ActionKind::MutateArtifact,
        target_artifact_id: Some("artifact_session_rs".to_string()),
        target_verification_id: None,
        estimated_magnitude: 14.0,
    };
    let verdict = kernel.evaluate_proposal(&fourth_edit, &directive, &graph);
    assert!(
        matches!(verdict, ActionVerdict::Denied { .. }),
        "expected 4th blind edit to be blocked, got {verdict:?}"
    );

    // Escape hatch: UpdateThesisContract is Allowed even under RequireTheoryReconciliation
    let reconcile_prop = mod_exocortex::ActorActionProposal {
        proposal_id: Uuid::new_v4(),
        actor_id: "pi_coding_agent".to_string(),
        action_kind: ActionKind::UpdateThesisContract,
        target_artifact_id: Some("artifact_session_rs".to_string()),
        target_verification_id: None,
        estimated_magnitude: 1.0,
    };
    assert!(matches!(
        kernel.evaluate_proposal(&reconcile_prop, &directive, &graph),
        ActionVerdict::Allowed { .. }
    ));

    // Reconcile the shared ThesisNode and verify the edit clears
    assert!(graph.reconcile_thesis(
        "thesis_session_state",
        "Split OAuth identity claims from Billing entitlement tokens",
        1_220
    ));
    let next_directive = kernel.compute_directive(1_225, &graph, 0.85, None);
    assert_eq!(next_directive.clearance_gate, ClearanceGate::Unrestricted);
    assert!(matches!(
        kernel.evaluate_proposal(&fourth_edit, &next_directive, &graph),
        ActionVerdict::Allowed { .. }
    ));
}

#[test]
fn test_multi_project_boundary_shockwave() {
    let mut graph = IntentExecutionGraph::new(50.0);
    commit_graph_delta(
        &mut graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![
                ProjectScopeNode {
                    scope_id: "repo_shared_auth".to_string(),
                    upstream_contract_dependencies: vec![],
                },
                ProjectScopeNode {
                    scope_id: "repo_web_client".to_string(),
                    upstream_contract_dependencies: vec!["art_shared_token_schema".to_string()],
                },
                ProjectScopeNode {
                    scope_id: "repo_mobile".to_string(),
                    upstream_contract_dependencies: vec!["art_shared_token_schema".to_string()],
                },
            ],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_shared_token".to_string(),
                scope_id: "repo_shared_auth".to_string(),
                statement: "Auth token payload preserves backward-compatible v1 sub/exp claims"
                    .to_string(),
                linked_intent_ids: vec!["intent_auth_contract".to_string()],
                linked_artifact_ids: vec!["art_shared_token_schema".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.70,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_artifacts: vec![
                ArtifactNode {
                    artifact_id: "art_shared_token_schema".to_string(),
                    label: "token_schema.proto".to_string(),
                    linked_intent_ids: vec!["intent_auth_contract".to_string()],
                    role: ArtifactRole::BoundaryContract,
                    scope_id: Some("repo_shared_auth".to_string()),
                    ..Default::default()
                },
                ArtifactNode {
                    artifact_id: "art_web_session".to_string(),
                    label: "web/src/session.ts".to_string(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("repo_web_client".to_string()),
                    ..Default::default()
                },
                ArtifactNode {
                    artifact_id: "art_mobile_session".to_string(),
                    label: "mobile/SessionClient.kt".to_string(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("repo_mobile".to_string()),
                    ..Default::default()
                },
            ],
            upserted_verifications: vec![
                VerificationNode {
                    verification_id: "ver_web_e2e".to_string(),
                    label: "web_client_contract_tests".to_string(),
                    linked_artifact_id: "art_web_session".to_string(),
                    status: VerificationStatus::Passing,
                    last_run_at: 100,
                    ..Default::default()
                },
                VerificationNode {
                    verification_id: "ver_mobile_e2e".to_string(),
                    label: "mobile_client_contract_tests".to_string(),
                    linked_artifact_id: "art_mobile_session".to_string(),
                    status: VerificationStatus::Passing,
                    last_run_at: 100,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();

    // Upstream repo mutates the BoundaryContract, then two downstream repos fail verification
    graph.record_session_delta(SessionTrajectoryDelta {
        session_id: "shared_auth_change".to_string(),
        timestamp_utc: 200,
        active_intent_id: "intent_auth_contract".to_string(),
        touched_artifact_ids: vec!["art_shared_token_schema".to_string()],
        boundary_churn: 15.0,
        leaf_churn: 0.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.85,
        ..Default::default()
    });
    graph.record_session_delta(SessionTrajectoryDelta {
        session_id: "web_regression".to_string(),
        timestamp_utc: 210,
        active_intent_id: "intent_web_integration".to_string(),
        touched_artifact_ids: vec!["art_web_session".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 5.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.15,
        ..Default::default()
    });
    graph.record_session_delta(SessionTrajectoryDelta {
        session_id: "mobile_regression".to_string(),
        timestamp_utc: 220,
        active_intent_id: "intent_mobile_integration".to_string(),
        touched_artifact_ids: vec!["art_mobile_session".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 5.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.12,
        ..Default::default()
    });

    let slice = graph
        .slice_bottleneck()
        .expect("BoundaryShockwave must be detected across downstream scopes");
    match &slice.churn_signature {
        ChurnSignature::BoundaryShockwave {
            source_contract_id,
            impacted_downstream_ids,
        } => {
            assert_eq!(source_contract_id, "art_shared_token_schema");
            assert!(impacted_downstream_ids.contains(&"art_web_session".to_string()));
            assert!(impacted_downstream_ids.contains(&"art_mobile_session".to_string()));
        }
        other => panic!("expected BoundaryShockwave, got {other:?}"),
    }

    let mut host = ExocortexHost::default();
    let (directive, _) = host.tick_and_realize(225, &graph, 0.25, None).unwrap();
    assert!(matches!(
        directive.clearance_gate,
        ClearanceGate::RequireTheoryReconciliation {
            conflict: ChurnSignature::BoundaryShockwave { .. }
        }
    ));
}

#[test]
fn test_theory_crystallization_theta_growth() {
    let mut graph = IntentExecutionGraph::new(50.0);
    commit_graph_delta(
        &mut graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_payments".to_string(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_idempotency".to_string(),
                scope_id: "repo_payments".to_string(),
                statement: "All payment handlers share an immutable IdempotencyKey contract"
                    .to_string(),
                linked_intent_ids: vec![
                    "feat_1_stripe".to_string(),
                    "feat_2_refunds".to_string(),
                    "feat_3_webhooks".to_string(),
                    "feat_4_invoices".to_string(),
                ],
                linked_artifact_ids: vec![
                    "art_idempotency_trait".to_string(),
                    "art_payment_handlers".to_string(),
                ],
                contradiction_count: 0,
                crystallization_score: 0.50,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_intents: (1..=4)
                .map(|idx| IntentNode {
                    intent_id: match idx {
                        1 => "feat_1_stripe".to_string(),
                        2 => "feat_2_refunds".to_string(),
                        3 => "feat_3_webhooks".to_string(),
                        _ => "feat_4_invoices".to_string(),
                    },
                    label: format!("Payment Feature {idx}"),
                    domain_slot: DomainId::Architecture,
                    deadline_window_active: false,
                    lifecycle_state: IntentLifecycleState::Fulfilled,
                    ..Default::default()
                })
                .collect(),
            upserted_artifacts: vec![
                ArtifactNode {
                    artifact_id: "art_idempotency_trait".to_string(),
                    label: "src/contracts/idempotency.rs".to_string(),
                    role: ArtifactRole::BoundaryContract,
                    scope_id: Some("repo_payments".to_string()),
                    ..Default::default()
                },
                ArtifactNode {
                    artifact_id: "art_payment_handlers".to_string(),
                    label: "src/handlers/payments.rs".to_string(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("repo_payments".to_string()),
                    ..Default::default()
                },
            ],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_payments".to_string(),
                label: "cargo test payments".to_string(),
                linked_artifact_id: "art_payment_handlers".to_string(),
                status: VerificationStatus::Untested,
                last_run_at: 0,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();

    for (idx, intent_id) in [
        "feat_1_stripe",
        "feat_2_refunds",
        "feat_3_webhooks",
        "feat_4_invoices",
    ]
    .iter()
    .enumerate()
    {
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: format!("leaf_sess_{}", idx + 1),
            timestamp_utc: 10_000 + (idx as u64) * 1_000,
            active_intent_id: (*intent_id).to_string(),
            touched_artifact_ids: vec!["art_payment_handlers".to_string()],
            boundary_churn: 0.0,
            leaf_churn: 15.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.92,
            ..Default::default()
        });
    }

    assert!(
        graph.theses[0].crystallization_score > 0.80,
        "expected Theta > 0.80, got {}",
        graph.theses[0].crystallization_score
    );
    assert_eq!(graph.theses[0].contradiction_count, 0);
    assert_eq!(
        graph.dominant_churn_signature(),
        ChurnSignature::LeafRefinement
    );
    assert!(graph.slice_bottleneck().is_none());

    let mut host = ExocortexHost::default();
    let (directive, _) = host.tick_and_realize(15_000, &graph, 0.92, None).unwrap();
    assert!(directive.mean_crystallization_theta > 0.80);
    assert_eq!(
        directive.dominant_churn_signature,
        ChurnSignature::LeafRefinement
    );
    assert_eq!(directive.clearance_gate, ClearanceGate::Unrestricted);
}

#[test]
fn test_standalone_mode_clean_execution() {
    let mut host = ExocortexHost::default();
    let mut graph = IntentExecutionGraph::new(50.0);
    commit_graph_delta(
        &mut graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_electron_ide".to_string(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_ipc_bridge".to_string(),
                scope_id: "repo_electron_ide".to_string(),
                statement: "IPC handlers validate JSON schemas before dispatching tool calls"
                    .to_string(),
                linked_intent_ids: vec!["intent_pi_harness".to_string()],
                linked_artifact_ids: vec!["art_ipc_ts".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_ipc_ts".to_string(),
                label: "src/ipc_bridge.ts".to_string(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("repo_electron_ide".to_string()),
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_ipc_ts".to_string(),
                label: "vitest ipc_bridge".to_string(),
                linked_artifact_id: "art_ipc_ts".to_string(),
                status: VerificationStatus::Untested,
                last_run_at: 0,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();

    let (directive, _) = host.tick_and_realize(5_000, &graph, 0.88, None).unwrap();
    assert_eq!(directive.operating_mode, OperatingMode::StandaloneGraphOnly);
    assert_eq!(directive.clearance_gate, ClearanceGate::Unrestricted);

    // Query theory over MCP in StandaloneGraphOnly mode
    let theory_res = host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_get_component_theory".to_string(),
            arguments: serde_json::json!({ "scope_id": "repo_electron_ide" }),
        },
        &directive,
        &graph,
    );
    match theory_res {
        mod_exocortex::McpResponse::ToolResult { is_error, content } => {
            assert!(!is_error);
            assert_eq!(content["theses"].as_array().unwrap().len(), 1);
            assert_eq!(content["churn_signature"], "LeafRefinement");
        }
        other => panic!("unexpected MCP tool response: {other:?}"),
    }

    // Check mutation allowed in clean standalone mode
    let check_res = host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_check_mutation".to_string(),
            arguments: serde_json::json!({
                "actor_id": "pi_cli_harness",
                "artifact_id": "art_ipc_ts",
                "estimated_magnitude": 10.0
            }),
        },
        &directive,
        &graph,
    );
    assert!(matches!(
        check_res,
        mod_exocortex::McpResponse::ToolResult {
            is_error: false,
            ..
        }
    ));

    // Record completed session delta via MCP and flush cleanly
    let record_res = host.handle_workstation_mcp_mut(
        McpRequest::CallTool {
            name: "symbiote_record_session_delta".to_string(),
            arguments: serde_json::json!({
                "session_id": "pi_standalone_1",
                "timestamp_utc": 5_020,
                "active_intent_id": "intent_pi_harness",
                "touched_artifact_ids": ["art_ipc_ts"],
                "boundary_churn": 0.0,
                "leaf_churn": 12.0,
                "verification_outcome": "Verified",
                "content_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "session_eta": 0.90
            }),
        },
        &directive,
        &mut graph,
    );
    assert!(matches!(
        record_res,
        mod_exocortex::McpResponse::ToolResult {
            is_error: false,
            ..
        }
    ));
    assert!((graph.mean_crystallization_theta() - 0.72).abs() < 1e-5);

    let mut ledger = DailyClaimLedger::default();
    let signals = host
        .flush_to_mod01(5_020, &mut graph, &mut ledger)
        .expect("Mod-01 ingest flush succeeds in StandaloneGraphOnly");
    assert_eq!(signals.len(), 2);
}

#[test]
fn test_read_only_mcp_record_delta_flushes_into_graph_c() {
    let mut host = ExocortexHost::default();
    let mut graph = IntentExecutionGraph::new(50.0);
    commit_graph_delta(
        &mut graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_worker".to_string(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_worker".to_string(),
                scope_id: "repo_worker".to_string(),
                statement: "Worker jobs remain idempotent".to_string(),
                linked_intent_ids: vec!["intent_worker".to_string()],
                linked_artifact_ids: vec!["art_worker_rs".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_worker_rs".to_string(),
                label: "src/worker.rs".to_string(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("repo_worker".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();

    let (directive, _) = host.tick_and_realize(2_000, &graph, 0.85, None).unwrap();
    let res = host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_record_session_delta".to_string(),
            arguments: serde_json::json!({
                "session_id": "ro_sess_1",
                "timestamp_utc": 2_010,
                "active_intent_id": "intent_worker",
                "touched_artifact_ids": ["art_worker_rs"],
                "boundary_churn": 0.0,
                "leaf_churn": 10.0,
                "verification_outcome": "Verified",
                "content_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "session_eta": 0.90
            }),
        },
        &directive,
        &graph,
    );
    assert!(matches!(
        res,
        mod_exocortex::McpResponse::ToolResult {
            is_error: false,
            ..
        }
    ));

    let mut ledger = DailyClaimLedger::default();
    let _ = host.flush_to_mod01(2_010, &mut graph, &mut ledger).unwrap();
    assert_eq!(graph.trajectory_history.len(), 1);
    assert!((graph.mean_crystallization_theta() - 0.72).abs() < 1e-5);
}

#[test]
fn test_federated_consensus_engine_cross_project_drift_and_mcp_warnings() {
    use mod_exocortex::{
        CrossProjectDriftKind, FederatedConsensusEngine, RESOURCE_FEDERATED_ALIGNMENT,
    };
    use symbiote_core::ArenaScope;

    let mut auth_graph = IntentExecutionGraph::with_arena(
        "repo_shared_auth",
        ArenaScope::Repository,
        Some(DomainId::Architecture),
        50.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut auth_graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_shared_auth".to_string(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_shared_token".to_string(),
                scope_id: "repo_shared_auth".to_string(),
                statement: "Auth token payload preserves backward-compatible v1 sub/exp claims"
                    .to_string(),
                linked_intent_ids: vec!["intent_auth_contract".to_string()],
                linked_artifact_ids: vec!["art_shared_token_schema".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.70,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_shared_token_schema".to_string(),
                label: "token_schema.proto".to_string(),
                linked_intent_ids: vec!["intent_auth_contract".to_string()],
                role: ArtifactRole::BoundaryContract,
                scope_id: Some("repo_shared_auth".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    auth_graph.record_session_delta(SessionTrajectoryDelta {
        session_id: "fed_auth_change".to_string(),
        timestamp_utc: 200,
        active_intent_id: "intent_auth_contract".to_string(),
        touched_artifact_ids: vec!["art_shared_token_schema".to_string()],
        boundary_churn: 15.0,
        leaf_churn: 0.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.85,
        ..Default::default()
    });

    let mut web_graph = IntentExecutionGraph::with_arena(
        "repo_web_client",
        ArenaScope::Repository,
        Some(DomainId::Architecture),
        50.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut web_graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_web_client".to_string(),
                upstream_contract_dependencies: vec!["art_shared_token_schema".to_string()],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_web_session".to_string(),
                label: "web/src/session.ts".to_string(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("repo_web_client".to_string()),
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_web_e2e".to_string(),
                label: "web_client_contract_tests".to_string(),
                linked_artifact_id: "art_web_session".to_string(),
                status: VerificationStatus::Passing,
                last_run_at: 100,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    web_graph.record_session_delta(SessionTrajectoryDelta {
        session_id: "fed_web_regression".to_string(),
        timestamp_utc: 210,
        active_intent_id: "intent_web_integration".to_string(),
        touched_artifact_ids: vec!["art_web_session".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 5.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.15,
        ..Default::default()
    });

    let mut mobile_graph = IntentExecutionGraph::with_arena(
        "repo_mobile",
        ArenaScope::Repository,
        Some(DomainId::Architecture),
        50.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut mobile_graph,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_mobile".to_string(),
                upstream_contract_dependencies: vec!["art_shared_token_schema".to_string()],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_mobile_session".to_string(),
                label: "mobile/SessionClient.kt".to_string(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("repo_mobile".to_string()),
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_mobile_e2e".to_string(),
                label: "mobile_client_contract_tests".to_string(),
                linked_artifact_id: "art_mobile_session".to_string(),
                status: VerificationStatus::Passing,
                last_run_at: 100,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    mobile_graph.record_session_delta(SessionTrajectoryDelta {
        session_id: "fed_mobile_regression".to_string(),
        timestamp_utc: 220,
        active_intent_id: "intent_mobile_integration".to_string(),
        touched_artifact_ids: vec!["art_mobile_session".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 5.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.12,
        ..Default::default()
    });

    let mut engine = FederatedConsensusEngine::new();
    engine.mount_repository("repo_shared_auth", "proj_work_platform", auth_graph.clone());
    engine.mount_repository("repo_web_client", "proj_work_platform", web_graph);
    engine.mount_repository("repo_mobile", "proj_work_platform", mobile_graph);
    let report = engine.synchronize_and_evaluate();
    assert_eq!(report.mounted_arena_count, 3);
    assert_eq!(report.repository_count, 3);
    assert!(report
        .drift_warnings
        .iter()
        .any(|w| w.drift_kind == CrossProjectDriftKind::BoundaryShockwave));

    let mut host = ExocortexHost {
        federation: engine,
        ..Default::default()
    };
    let (directive, _) = host.tick_and_realize(230, &auth_graph, 0.85, None).unwrap();
    assert!(matches!(
        directive.clearance_gate,
        ClearanceGate::RequireTheoryReconciliation {
            conflict: ChurnSignature::BoundaryShockwave { .. }
        }
    ));

    // MCP tool exposes federated alignment & drift warnings
    let fed_res = host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_get_federated_alignment".to_string(),
            arguments: serde_json::json!({}),
        },
        &directive,
        &auth_graph,
    );
    match fed_res {
        mod_exocortex::McpResponse::ToolResult { is_error, content } => {
            assert!(!is_error);
            assert_eq!(content["mounted_arena_count"], 3);
            assert_eq!(content["repository_count"], 3);
            assert!(!content["drift_warnings"].as_array().unwrap().is_empty());
        }
        other => panic!("unexpected MCP federated alignment response: {other:?}"),
    }

    let filtered_res = host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_get_federated_alignment".to_string(),
            arguments: serde_json::json!({ "arena_id": "proj_nonexistent" }),
        },
        &directive,
        &auth_graph,
    );
    match filtered_res {
        mod_exocortex::McpResponse::ToolResult { is_error, content } => {
            assert!(!is_error);
            assert_eq!(content["project_count"], 0);
            assert!(content["layer_summaries"].as_array().unwrap().is_empty());
        }
        other => panic!("unexpected filtered MCP federated alignment response: {other:?}"),
    }

    let theory_res = host.workstation.handle_mcp_request(
        McpRequest::CallTool {
            name: "symbiote_get_component_theory".to_string(),
            arguments: serde_json::json!({ "scope_id": "repo_shared_auth" }),
        },
        &directive,
        &auth_graph,
    );
    match theory_res {
        mod_exocortex::McpResponse::ToolResult { content, .. } => {
            assert!(!content["federated_drift_warnings"]
                .as_array()
                .unwrap()
                .is_empty());
        }
        other => panic!("unexpected MCP component theory response: {other:?}"),
    }

    let resource_res = host.workstation.handle_mcp_request(
        McpRequest::ReadResource {
            uri: RESOURCE_FEDERATED_ALIGNMENT.to_string(),
        },
        &directive,
        &auth_graph,
    );
    assert!(matches!(
        resource_res,
        mod_exocortex::McpResponse::ResourceContent { .. }
    ));
}

#[test]
fn test_project_graph_bin_portability_and_isolation() {
    use mod_exocortex::{load_project_graph_bin, save_project_graph_bin, FederatedConsensusEngine};
    use symbiote_core::ArenaScope;

    let temp_dir = std::env::temp_dir().join(format!("symbiote_proj_bin_{}", Uuid::new_v4()));
    let bin_path = temp_dir.join(".symbiote").join("project_graph.bin");
    let lens_path = temp_dir.join(".symbiote").join("active_lens.md");

    let mut project_a = IntentExecutionGraph::with_arena(
        "Project_A",
        ArenaScope::Project,
        Some(DomainId::Architecture),
        25.0,
    );
    mod_exocortex::commit_graph_delta(
        &mut project_a,
        "test",
        0,
        GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "intent_a".to_string(),
                label: "Build Project A".to_string(),
                domain_slot: DomainId::Architecture,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_a_main".to_string(),
                label: "src/project_a_secret.rs".to_string(),
                linked_intent_ids: vec!["intent_a".to_string()],
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("Project_A".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();

    // Save directly and also test driver auto-persistence on realize_directive
    save_project_graph_bin(&project_a, &bin_path).unwrap();
    let mut loaded = load_project_graph_bin(&bin_path).unwrap();
    assert_eq!(loaded, project_a);

    // Corruption detection via CRC32
    let mut raw = fs::read(&bin_path).unwrap();
    let last_idx = raw.len() - 1;
    raw[last_idx] ^= 0xFF;
    fs::write(&bin_path, &raw).unwrap();
    assert!(load_project_graph_bin(&bin_path).is_err());

    // Driver realizes both active_lens.md and project_graph.bin without unrelated personal nodes
    let mut host = ExocortexHost::new(
        ExocortexConfig::default(),
        WorkstationArenaDriver::with_project_graph_path(Some(lens_path), bin_path.clone()),
    );
    host.tick_and_realize(500, &project_a, 0.90, None).unwrap();
    loaded = load_project_graph_bin(&bin_path).unwrap();
    assert_eq!(loaded.resolved_arena_id(), "Project_A");

    let mut engine = FederatedConsensusEngine::new();
    engine
        .mount_arena_from_file("Project_A", Some("work_environment".to_string()), &bin_path)
        .unwrap();
    assert_eq!(engine.mounted_arena_count(), 1);
    assert!(engine
        .arena_graph("Project_A")
        .unwrap()
        .artifacts
        .iter()
        .all(|a| a.label != "unrelated_archive"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_project_rollup_into_work_environment_detects_cross_project_oscillation() {
    use mod_exocortex::FederatedConsensusEngine;
    use symbiote_core::ArenaScope;

    let mut api_repo = IntentExecutionGraph::with_arena(
        "repo_work_api",
        ArenaScope::Repository,
        Some(DomainId::Delivery),
        50.0,
    )
    .with_parent("proj_backend_platform");
    mod_exocortex::commit_graph_delta(
        &mut api_repo,
        "test",
        0,
        GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "intent_midnight_sprint".to_string(),
                label: "Urgent production hotfix".to_string(),
                domain_slot: DomainId::Delivery,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_hotfix_rs".to_string(),
                label: "src/secret_work_file.rs".to_string(),
                role: ArtifactRole::InternalImplementation,
                accumulated_churn: 65.0,
                mean_convergence_eta: 0.25,
                last_touched_at: 1_000,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    api_repo.record_session_delta(SessionTrajectoryDelta {
        session_id: "work_1".to_string(),
        timestamp_utc: 1_000,
        active_intent_id: "intent_midnight_sprint".to_string(),
        touched_artifact_ids: vec!["art_hotfix_rs".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 65.0,
        verification_outcome: InvariantStatus::UnverifiedChurn,
        session_eta: 0.25,
        ..Default::default()
    });

    let mut docs_repo = IntentExecutionGraph::with_arena(
        "repo_infra_migration",
        ArenaScope::Repository,
        Some(DomainId::Verification),
        50.0,
    )
    .with_parent("proj_infra_platform");
    mod_exocortex::commit_graph_delta(
        &mut docs_repo,
        "test",
        0,
        GraphDelta {
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_schema_safety".to_string(),
                scope_id: "repo_infra_migration".to_string(),
                statement: "Preserve reproducible verification invariants across services"
                    .to_string(),
                linked_intent_ids: vec!["intent_infra_audit".to_string()],
                linked_artifact_ids: vec!["art_infra_spec".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.50,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_intents: vec![IntentNode {
                intent_id: "intent_infra_audit".to_string(),
                label: "Verify zero-downtime migration plan".to_string(),
                domain_slot: DomainId::Verification,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_infra_spec".to_string(),
                label: "infra/migration_notes.md".to_string(),
                role: ArtifactRole::InternalImplementation,
                accumulated_churn: 10.0,
                mean_convergence_eta: 0.88,
                last_touched_at: 2_000,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    docs_repo.record_session_delta(SessionTrajectoryDelta {
        session_id: "infra_1".to_string(),
        timestamp_utc: 2_000,
        active_intent_id: "intent_infra_audit".to_string(),
        touched_artifact_ids: vec!["art_infra_spec".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 10.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.88,
        ..Default::default()
    });

    let mut api_repo_2 = api_repo.clone();
    api_repo_2.record_session_delta(SessionTrajectoryDelta {
        session_id: "work_2".to_string(),
        timestamp_utc: 3_000,
        active_intent_id: "intent_midnight_sprint".to_string(),
        touched_artifact_ids: vec!["art_hotfix_rs".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 60.0,
        verification_outcome: InvariantStatus::UnverifiedChurn,
        session_eta: 0.22,
        ..Default::default()
    });

    let mut env_graph = IntentExecutionGraph::with_arena(
        "work_environment",
        ArenaScope::MetaFederation,
        None,
        50.0,
    );

    let mut backend_engine = FederatedConsensusEngine::new();
    backend_engine.mount_repository("repo_work_api", "proj_backend_platform", api_repo);
    backend_engine.rollup_into_environment_graph(&mut env_graph);

    let mut infra_engine = FederatedConsensusEngine::new();
    infra_engine.mount_repository("repo_infra_migration", "proj_infra_platform", docs_repo);
    infra_engine.rollup_into_environment_graph(&mut env_graph);

    backend_engine.mount_repository("repo_work_api", "proj_backend_platform", api_repo_2);
    let report = backend_engine.rollup_into_environment_graph(&mut env_graph);

    assert!(env_graph.artifacts.iter().all(
        |a| !a.label.contains("secret_work_file.rs") && !a.label.contains("migration_notes.md")
    ));
    let slice = report
        .environment_bottleneck
        .expect("MetaFederation graph must detect cross-project oscillation");
    assert!(matches!(
        slice.churn_signature,
        ChurnSignature::OscillatingConflict { .. }
    ));
}
