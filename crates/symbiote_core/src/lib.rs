#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod continuity;
pub mod schemas;
pub mod traits;

pub use continuity::*;
pub use schemas::*;
pub use traits::*;
pub use uuid;

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::string::ToString;
    use alloc::vec;

    fn commit_delta(graph: &mut IntentExecutionGraph, delta: GraphDelta) -> [u8; 32] {
        let candidate = CandidateGraphDelta::new("test_harness", 1_760_000_000, delta)
            .with_expected_parent(graph.canonical_symbolic_digest());
        let verified =
            CommitAuthority::verify(graph, candidate, 1_760_000_000).expect("verify delta");
        graph.commit(verified).expect("commit delta")
    }

    #[test]
    fn test_posture_l1_normalization() {
        let mut map = BTreeMap::new();
        map.insert(PostureAxis::Preservation, 2.0);
        map.insert(PostureAxis::Adaptation, 1.0);
        map.insert(PostureAxis::Override, 1.0);
        map.insert(PostureAxis::Unbound, 0.0);

        normalize_posture_vector(&mut map);

        let sum: f64 = map.values().sum();
        assert!((sum - 1.0).abs() < 1e-12);
        assert!((map[&PostureAxis::Preservation] - 0.50).abs() < 1e-12);
        assert!((map[&PostureAxis::Adaptation] - 0.25).abs() < 1e-12);
        assert!((map[&PostureAxis::Override] - 0.25).abs() < 1e-12);
    }

    #[test]
    fn test_intent_execution_graph_bottleneck_slicing_and_realize() {
        let mut graph = IntentExecutionGraph::new(10.0);
        let delta = GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "intent:consensus".to_string(),
                label: "Distributed Consensus".to_string(),
                domain_slot: DomainId::Implementation,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art:raft_log".to_string(),
                label: "raft_log.rs".to_string(),
                linked_intent_ids: vec!["intent:consensus".to_string()],
                accumulated_churn: 0.0,
                last_touched_at: 1_700_000_000,
                mean_convergence_eta: 1.0,
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver:raft_log".to_string(),
                label: "raft_log_test_suite".to_string(),
                linked_artifact_id: "art:raft_log".to_string(),
                status: VerificationStatus::Untested,
                last_run_at: 0,
                ..Default::default()
            }],
            ..Default::default()
        };
        commit_delta(&mut graph, delta);

        // Simulate unverified churn exceeding threshold (12.5 > 10.0) with low eta (0.18)
        graph.record_artifact_activity(
            "art:raft_log",
            12.5,
            0.18,
            InvariantStatus::UnverifiedChurn,
            1_700_003_600,
        );

        let slice = graph
            .slice_bottleneck()
            .expect("Expected bottleneck slice when churn exceeds threshold with Untested gate");
        assert_eq!(slice.intent_label, "Distributed Consensus");
        assert_eq!(slice.artifact_label, "raft_log.rs");
        assert_eq!(slice.broken_or_unrun_verification, "raft_log_test_suite");
        assert!((slice.unverified_hours_or_churn - 12.5).abs() < 1e-4);

        // Once verified, bottleneck slice clears
        graph.record_artifact_activity(
            "art:raft_log",
            2.0,
            0.88,
            InvariantStatus::Verified,
            1_700_007_200,
        );
        assert!(graph.slice_bottleneck().is_none());
    }

    #[test]
    fn test_epistemic_trajectory_theta_oscillation_shockwave_and_blind_drift() {
        // 1. BlindDrift when churn exceeds threshold with zero verification runs / theses
        let mut drift_graph = IntentExecutionGraph::new(10.0);
        commit_delta(
            &mut drift_graph,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "i_drift".into(),
                    label: "Uncharted Module".into(),
                    domain_slot: DomainId::Architecture,
                    deadline_window_active: false,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "a_drift".into(),
                    label: "drift.rs".into(),
                    linked_intent_ids: vec!["i_drift".into()],
                    accumulated_churn: 15.0,
                    mean_convergence_eta: 0.25,
                    last_touched_at: 100,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let drift_slice = drift_graph.slice_bottleneck().expect("BlindDrift slice");
        assert_eq!(drift_slice.churn_signature, ChurnSignature::BlindDrift);
        assert!((drift_slice.thesis_crystallization_theta - 0.0).abs() < 1e-6);

        // 2. LeafRefinement -> Theta climbs above 0.80 over 4 consecutive verified leaf features
        let mut leaf_graph = IntentExecutionGraph::new(20.0);
        commit_delta(
            &mut leaf_graph,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "repo_core".into(),
                    upstream_contract_dependencies: vec![],
                }],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_tokens".into(),
                    scope_id: "repo_core".into(),
                    statement: "Tokens are stateless Ed25519 claims".into(),
                    linked_intent_ids: vec!["f1".into(), "f2".into(), "f3".into(), "f4".into()],
                    linked_artifact_ids: vec!["art_contract".into(), "art_leaf".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.50,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "art_contract".into(),
                        label: "src/contract.rs".into(),
                        role: ArtifactRole::BoundaryContract,
                        scope_id: Some("repo_core".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_leaf".into(),
                        label: "src/leaf.rs".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_core".into()),
                        ..Default::default()
                    },
                ],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_leaf".into(),
                    label: "cargo test leaf".into(),
                    linked_artifact_id: "art_leaf".into(),
                    status: VerificationStatus::Untested,
                    last_run_at: 0,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        for idx in 1..=4 {
            leaf_graph.record_session_delta(SessionTrajectoryDelta {
                session_id: alloc::format!("sess_{idx}"),
                timestamp_utc: 1_000 + idx * 100,
                active_intent_id: alloc::format!("f{idx}"),
                touched_artifact_ids: vec!["art_leaf".into()],
                boundary_churn: 0.0,
                leaf_churn: 12.0,
                verification_outcome: InvariantStatus::Verified,
                session_eta: 0.90,
                ..Default::default()
            });
        }
        assert!(leaf_graph.mean_crystallization_theta() > 0.80);
        assert_eq!(
            leaf_graph.dominant_churn_signature(),
            ChurnSignature::LeafRefinement
        );
        assert!(leaf_graph.slice_bottleneck().is_none());

        // 3. OscillatingConflict (A -> B -> A) clears upon thesis reconciliation
        let mut osc_graph = IntentExecutionGraph::new(50.0);
        commit_delta(
            &mut osc_graph,
            GraphDelta {
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_session".into(),
                    scope_id: "repo_core".into(),
                    statement: "Session claims are immutable".into(),
                    linked_intent_ids: vec!["intent_oauth".into(), "intent_billing".into()],
                    linked_artifact_ids: vec!["artifact_session_rs".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "artifact_session_rs".into(),
                    label: "src/session.rs".into(),
                    role: ArtifactRole::BoundaryContract,
                    linked_intent_ids: vec!["intent_oauth".into(), "intent_billing".into()],
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        for (idx, intent, ts) in [
            ("s1", "intent_oauth", 100u64),
            ("s2", "intent_billing", 200),
            ("s3", "intent_oauth", 300),
        ] {
            osc_graph.record_session_delta(SessionTrajectoryDelta {
                session_id: idx.into(),
                timestamp_utc: ts,
                active_intent_id: intent.into(),
                touched_artifact_ids: vec!["artifact_session_rs".into()],
                boundary_churn: 8.0,
                leaf_churn: 2.0,
                verification_outcome: InvariantStatus::UnverifiedChurn,
                session_eta: 0.35,
                ..Default::default()
            });
        }
        let osc_slice = osc_graph
            .slice_bottleneck()
            .expect("OscillatingConflict detected");
        assert_eq!(
            osc_slice.churn_signature,
            ChurnSignature::OscillatingConflict {
                conflicting_intent_a: "intent_oauth".into(),
                conflicting_intent_b: "intent_billing".into(),
                contested_artifact_id: "artifact_session_rs".into(),
            }
        );
        assert_eq!(osc_graph.theses[0].contradiction_count, 3);
        assert!(osc_graph.reconcile_thesis(
            "thesis_session",
            "Session claims separate OAuth identity and Billing entitlements",
            350
        ));
        assert!(osc_graph.slice_bottleneck().is_none());

        // 4. BoundaryShockwave across 3 ProjectScopeNodes
        let mut shock_graph = IntentExecutionGraph::new(50.0);
        commit_delta(
            &mut shock_graph,
            GraphDelta {
                upserted_scopes: vec![
                    ProjectScopeNode {
                        scope_id: "repo_shared_auth".into(),
                        upstream_contract_dependencies: vec![],
                    },
                    ProjectScopeNode {
                        scope_id: "repo_web_client".into(),
                        upstream_contract_dependencies: vec!["art_auth_contract".into()],
                    },
                    ProjectScopeNode {
                        scope_id: "repo_mobile".into(),
                        upstream_contract_dependencies: vec!["art_auth_contract".into()],
                    },
                ],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "art_auth_contract".into(),
                        label: "auth_contract.proto".into(),
                        role: ArtifactRole::BoundaryContract,
                        scope_id: Some("repo_shared_auth".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_web_auth".into(),
                        label: "web/auth_client.ts".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_web_client".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_mobile_auth".into(),
                        label: "mobile/auth_client.kt".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_mobile".into()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        shock_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "auth_break".into(),
            timestamp_utc: 500,
            active_intent_id: "intent_token_v2".into(),
            touched_artifact_ids: vec!["art_auth_contract".into()],
            boundary_churn: 10.0,
            leaf_churn: 0.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.80,
            ..Default::default()
        });
        shock_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "web_fail".into(),
            timestamp_utc: 510,
            active_intent_id: "intent_web_sync".into(),
            touched_artifact_ids: vec!["art_web_auth".into()],
            boundary_churn: 0.0,
            leaf_churn: 4.0,
            verification_outcome: InvariantStatus::BrokenConstraint,
            session_eta: 0.15,
            ..Default::default()
        });
        shock_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "mobile_fail".into(),
            timestamp_utc: 520,
            active_intent_id: "intent_mobile_sync".into(),
            touched_artifact_ids: vec!["art_mobile_auth".into()],
            boundary_churn: 0.0,
            leaf_churn: 4.0,
            verification_outcome: InvariantStatus::BrokenConstraint,
            session_eta: 0.15,
            ..Default::default()
        });
        let shock_slice = shock_graph
            .slice_bottleneck()
            .expect("BoundaryShockwave detected");
        assert_eq!(
            shock_slice.churn_signature,
            ChurnSignature::BoundaryShockwave {
                source_contract_id: "art_auth_contract".into(),
                impacted_downstream_ids: vec!["art_web_auth".into(), "art_mobile_auth".into(),],
            }
        );
    }

    #[test]
    fn test_oscillation_clears_on_verified_delta_and_stays_cleared_after_reconciliation() {
        let mut graph = IntentExecutionGraph::new(50.0);
        commit_delta(
            &mut graph,
            GraphDelta {
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_session".into(),
                    scope_id: "repo_core".into(),
                    statement: "Session claims are immutable".into(),
                    linked_intent_ids: vec!["intent_oauth".into(), "intent_billing".into()],
                    linked_artifact_ids: vec!["artifact_session_rs".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "artifact_session_rs".into(),
                    label: "src/session.rs".into(),
                    role: ArtifactRole::BoundaryContract,
                    linked_intent_ids: vec!["intent_oauth".into(), "intent_billing".into()],
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_session".into(),
                    label: "cargo test session".into(),
                    linked_artifact_id: "artifact_session_rs".into(),
                    status: VerificationStatus::Untested,
                    last_run_at: 0,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );

        for (sid, iid, ts) in [
            ("s1", "intent_oauth", 100u64),
            ("s2", "intent_billing", 200),
            ("s3", "intent_oauth", 300),
        ] {
            graph.record_session_delta(SessionTrajectoryDelta {
                session_id: sid.into(),
                timestamp_utc: ts,
                active_intent_id: iid.into(),
                touched_artifact_ids: vec!["artifact_session_rs".into()],
                boundary_churn: 12.0,
                leaf_churn: 2.0,
                verification_outcome: InvariantStatus::UnverifiedChurn,
                session_eta: 0.30,
                ..Default::default()
            });
        }
        assert!(matches!(
            graph.slice_bottleneck().map(|s| s.churn_signature),
            Some(ChurnSignature::OscillatingConflict { .. })
        ));

        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "s4_pass".into(),
            timestamp_utc: 400,
            active_intent_id: "intent_pi_work".into(),
            touched_artifact_ids: vec!["artifact_session_rs".into()],
            boundary_churn: 0.0,
            leaf_churn: 8.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.92,
            ..Default::default()
        });
        assert!(
            graph.slice_bottleneck().is_none(),
            "passing verified session delta must clear prior OscillatingConflict"
        );

        let mut rec_graph = IntentExecutionGraph::new(50.0);
        commit_delta(
            &mut rec_graph,
            GraphDelta {
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_session".into(),
                    scope_id: "repo_core".into(),
                    statement: "Original statement".into(),
                    linked_intent_ids: vec!["intent_oauth".into(), "intent_billing".into()],
                    linked_artifact_ids: vec!["artifact_session_rs".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "artifact_session_rs".into(),
                    label: "src/session.rs".into(),
                    role: ArtifactRole::BoundaryContract,
                    linked_intent_ids: vec!["intent_oauth".into(), "intent_billing".into()],
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        for (sid, iid, ts) in [
            ("s1", "intent_oauth", 100u64),
            ("s2", "intent_billing", 200),
            ("s3", "intent_oauth", 300),
        ] {
            rec_graph.record_session_delta(SessionTrajectoryDelta {
                session_id: sid.into(),
                timestamp_utc: ts,
                active_intent_id: iid.into(),
                touched_artifact_ids: vec!["artifact_session_rs".into()],
                boundary_churn: 12.0,
                leaf_churn: 2.0,
                verification_outcome: InvariantStatus::UnverifiedChurn,
                session_eta: 0.30,
                ..Default::default()
            });
        }
        assert!(!rec_graph.reconcile_thesis("thesis_session", "   ", 320));
        let pre_hash = rec_graph.compute_state_hash();
        assert!(rec_graph.reconcile_thesis(
            "thesis_session",
            "Split OAuth identity claims from Billing entitlements",
            350
        ));
        assert_ne!(pre_hash, rec_graph.compute_state_hash());
        assert!(rec_graph.slice_bottleneck().is_none());

        rec_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "s4_clean".into(),
            timestamp_utc: 500,
            active_intent_id: "intent_billing".into(),
            touched_artifact_ids: vec!["artifact_session_rs".into()],
            boundary_churn: 0.0,
            leaf_churn: 6.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.90,
            ..Default::default()
        });
        assert!(
            rec_graph.slice_bottleneck().is_none(),
            "clean edit after thesis reconciliation must not resurrect stale oscillation"
        );
    }

    #[test]
    fn test_shockwave_edge_cases_and_trajectory_history_cap() {
        let mut graph = IntentExecutionGraph::new(50.0);
        commit_delta(
            &mut graph,
            GraphDelta {
                upserted_scopes: vec![
                    ProjectScopeNode {
                        scope_id: "repo_up".into(),
                        upstream_contract_dependencies: vec![],
                    },
                    ProjectScopeNode {
                        scope_id: "repo_w".into(),
                        upstream_contract_dependencies: vec!["art_c".into()],
                    },
                    ProjectScopeNode {
                        scope_id: "repo_m".into(),
                        upstream_contract_dependencies: vec!["art_c".into()],
                    },
                ],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "th_c".into(),
                    scope_id: "repo_up".into(),
                    statement: "Contract v1".into(),
                    linked_intent_ids: vec![],
                    linked_artifact_ids: vec!["art_c".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.7,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "art_c".into(),
                        label: "contract.rs".into(),
                        role: ArtifactRole::BoundaryContract,
                        scope_id: Some("repo_up".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_leaf".into(),
                        label: "leaf.rs".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_up".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_w".into(),
                        label: "w.ts".into(),
                        scope_id: Some("repo_w".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_m".into(),
                        label: "m.kt".into(),
                        scope_id: Some("repo_m".into()),
                        ..Default::default()
                    },
                ],
                upserted_verifications: vec![
                    VerificationNode {
                        verification_id: "v_w".into(),
                        label: "vw".into(),
                        linked_artifact_id: "art_w".into(),
                        status: VerificationStatus::Passing,
                        last_run_at: 50,
                        ..Default::default()
                    },
                    VerificationNode {
                        verification_id: "v_m".into(),
                        label: "vm".into(),
                        linked_artifact_id: "art_m".into(),
                        status: VerificationStatus::Passing,
                        last_run_at: 50,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "leaf_only_churn".into(),
            timestamp_utc: 100,
            active_intent_id: "i1".into(),
            touched_artifact_ids: vec!["art_c".into(), "art_leaf".into()],
            boundary_churn: 0.0,
            leaf_churn: 10.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.9,
            ..Default::default()
        });
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "w_fail".into(),
            timestamp_utc: 110,
            active_intent_id: "i2".into(),
            touched_artifact_ids: vec!["art_w".into()],
            boundary_churn: 0.0,
            leaf_churn: 3.0,
            verification_outcome: InvariantStatus::BrokenConstraint,
            session_eta: 0.2,
            ..Default::default()
        });
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "m_fail".into(),
            timestamp_utc: 120,
            active_intent_id: "i3".into(),
            touched_artifact_ids: vec!["art_m".into()],
            boundary_churn: 0.0,
            leaf_churn: 3.0,
            verification_outcome: InvariantStatus::BrokenConstraint,
            session_eta: 0.2,
            ..Default::default()
        });
        assert!(
            !matches!(
                graph.slice_bottleneck().map(|s| s.churn_signature),
                Some(ChurnSignature::BoundaryShockwave { .. })
            ),
            "boundary_churn=0.0 mixed commit must not trigger BoundaryShockwave"
        );

        let mut wave_graph = graph.clone();
        wave_graph.trajectory_history.clear();
        wave_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "contract_edit".into(),
            timestamp_utc: 200,
            active_intent_id: "i_break".into(),
            touched_artifact_ids: vec!["art_c".into()],
            boundary_churn: 12.0,
            leaf_churn: 0.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.85,
            ..Default::default()
        });
        assert!(wave_graph.reconcile_thesis("th_c", "Contract v2", 220));
        commit_delta(
            &mut wave_graph,
            GraphDelta {
                verification_status_updates: vec![
                    ("v_w".into(), VerificationStatus::Failing, 250),
                    ("v_m".into(), VerificationStatus::Failing, 250),
                ],
                ..Default::default()
            },
        );
        assert!(
            matches!(
                wave_graph.slice_bottleneck().map(|s| s.churn_signature),
                Some(ChurnSignature::BoundaryShockwave { .. })
            ),
            "verification failure after thesis reconciliation must still surface BoundaryShockwave"
        );

        for idx in 0..200u64 {
            graph.record_session_delta(SessionTrajectoryDelta {
                session_id: alloc::format!("s_{idx}"),
                timestamp_utc: 1_000 + idx,
                active_intent_id: "i_steady".into(),
                touched_artifact_ids: vec!["art_leaf".into()],
                boundary_churn: 0.0,
                leaf_churn: 5.0,
                verification_outcome: InvariantStatus::Verified,
                session_eta: 0.9,
                ..Default::default()
            });
        }
        assert!(
            graph.trajectory_history.len() <= 64,
            "expected bounded trajectory_history, got {}",
            graph.trajectory_history.len()
        );
    }

    #[test]
    fn test_recursive_arena_distill_summary_strips_leaf_artifacts_at_repo_tier() {
        let mut graph = IntentExecutionGraph::with_arena(
            "repo_auth_service",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            20.0,
        )
        .with_parent("project_platform");
        commit_delta(
            &mut graph,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "repo_auth_service".into(),
                    upstream_contract_dependencies: vec![],
                }],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_auth_tokens".into(),
                    scope_id: "repo_auth_service".into(),
                    statement: "Tokens remain stateless Ed25519 claims".into(),
                    linked_intent_ids: vec!["intent_auth".into()],
                    linked_artifact_ids: vec!["art_contract".into(), "art_leaf".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.65,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_intents: vec![
                    IntentNode {
                        intent_id: "intent_auth".into(),
                        label: "Harden Auth Service".into(),
                        domain_slot: DomainId::Architecture,
                        deadline_window_active: true,
                        lifecycle_state: IntentLifecycleState::StrictContract,
                        ..Default::default()
                    },
                    IntentNode {
                        intent_id: "intent_candidate".into(),
                        label: "Candidate thought".into(),
                        domain_slot: DomainId::Architecture,
                        deadline_window_active: false,
                        lifecycle_state: IntentLifecycleState::Candidate {
                            inferred_at_utc: 100,
                            mention_count: 1,
                        },
                        ..Default::default()
                    },
                ],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "art_contract".into(),
                        label: "src/contracts/auth_trait.rs".into(),
                        role: ArtifactRole::BoundaryContract,
                        scope_id: Some("repo_auth_service".into()),
                        linked_intent_ids: vec!["intent_auth".into()],
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_leaf".into(),
                        label: "src/internal/token_impl.rs".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_auth_service".into()),
                        linked_intent_ids: vec!["intent_auth".into()],
                        ..Default::default()
                    },
                ],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_auth".into(),
                    label: "cargo test auth".into(),
                    linked_artifact_id: "art_leaf".into(),
                    status: VerificationStatus::Passing,
                    last_run_at: 1_000,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "sess_leaf_1".into(),
            timestamp_utc: 1_100,
            active_intent_id: "intent_auth".into(),
            touched_artifact_ids: vec!["art_leaf".into()],
            boundary_churn: 0.0,
            leaf_churn: 12.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.90,
            ..Default::default()
        });

        let summary: ArenaTrajectorySummary = graph.distill_summary(ArenaScope::Project);
        assert_eq!(summary.arena_id, "repo_auth_service");
        assert_eq!(summary.arena_scope, ArenaScope::Repository);
        assert_eq!(summary.parent_arena_id.as_deref(), Some("project_platform"));
        assert_eq!(summary.exported_contracts.len(), 1);
        assert_eq!(summary.exported_contracts[0].artifact_id, "art_contract");
        assert_eq!(summary.active_intents.len(), 1);
        assert_eq!(summary.active_intents[0].intent_id, "intent_auth");
        assert!(!summary.exported_theses[0]
            .linked_artifact_ids
            .contains(&"art_leaf".to_string()));
        assert!(summary.exported_theses[0]
            .linked_artifact_ids
            .contains(&"art_contract".to_string()));
        assert_eq!(summary.recent_trajectories.len(), 1);
        assert!(!summary.recent_trajectories[0]
            .touched_artifact_ids
            .contains(&"art_leaf".to_string()));
        assert!(summary.recent_trajectories[0]
            .touched_artifact_ids
            .contains(&"arena:repo_auth_service".to_string()));
        assert!(summary.mean_crystallization_theta > 0.70);
        assert!((summary.mean_convergence_eta - 0.90).abs() < 1e-5);
        assert_eq!(
            summary.dominant_churn_signature,
            ChurnSignature::LeafRefinement
        );
    }

    #[test]
    fn test_project_cluster_detects_cross_repo_shockwave_from_summaries() {
        let mut auth_graph = IntentExecutionGraph::with_arena(
            "repo_shared_auth",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            50.0,
        );
        commit_delta(
            &mut auth_graph,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "repo_shared_auth".into(),
                    upstream_contract_dependencies: vec![],
                }],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_shared_token".into(),
                    scope_id: "repo_shared_auth".into(),
                    statement: "Token schema preserves backward-compatible v1 claims".into(),
                    linked_intent_ids: vec!["intent_auth_contract".into()],
                    linked_artifact_ids: vec![
                        "art_shared_token_schema".into(),
                        "art_auth_impl".into(),
                    ],
                    contradiction_count: 0,
                    crystallization_score: 0.70,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "art_shared_token_schema".into(),
                        label: "token_schema.proto".into(),
                        linked_intent_ids: vec!["intent_auth_contract".into()],
                        role: ArtifactRole::BoundaryContract,
                        scope_id: Some("repo_shared_auth".into()),
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_auth_impl".into(),
                        label: "src/auth_internal.rs".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_shared_auth".into()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        auth_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "shared_auth_change".into(),
            timestamp_utc: 200,
            active_intent_id: "intent_auth_contract".into(),
            touched_artifact_ids: vec!["art_shared_token_schema".into()],
            boundary_churn: 15.0,
            leaf_churn: 0.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.85,
            ..Default::default()
        });

        let mut web_graph = IntentExecutionGraph::with_arena(
            "repo_web_client",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            50.0,
        );
        commit_delta(
            &mut web_graph,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "repo_web_client".into(),
                    upstream_contract_dependencies: vec!["art_shared_token_schema".into()],
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_web_session".into(),
                    label: "web/src/session.ts".into(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("repo_web_client".into()),
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_web_e2e".into(),
                    label: "web_client_contract_tests".into(),
                    linked_artifact_id: "art_web_session".into(),
                    status: VerificationStatus::Passing,
                    last_run_at: 100,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        web_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "web_regression".into(),
            timestamp_utc: 210,
            active_intent_id: "intent_web_integration".into(),
            touched_artifact_ids: vec!["art_web_session".into()],
            boundary_churn: 0.0,
            leaf_churn: 5.0,
            verification_outcome: InvariantStatus::BrokenConstraint,
            session_eta: 0.15,
            ..Default::default()
        });

        let mut mobile_graph = IntentExecutionGraph::with_arena(
            "repo_mobile",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            50.0,
        );
        commit_delta(
            &mut mobile_graph,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "repo_mobile".into(),
                    upstream_contract_dependencies: vec!["art_shared_token_schema".into()],
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_mobile_session".into(),
                    label: "mobile/SessionClient.kt".into(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("repo_mobile".into()),
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_mobile_e2e".into(),
                    label: "mobile_client_contract_tests".into(),
                    linked_artifact_id: "art_mobile_session".into(),
                    status: VerificationStatus::Passing,
                    last_run_at: 100,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        mobile_graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "mobile_regression".into(),
            timestamp_utc: 220,
            active_intent_id: "intent_mobile_integration".into(),
            touched_artifact_ids: vec!["art_mobile_session".into()],
            boundary_churn: 0.0,
            leaf_churn: 5.0,
            verification_outcome: InvariantStatus::BrokenConstraint,
            session_eta: 0.12,
            ..Default::default()
        });

        let mut cluster = IntentExecutionGraph::with_arena(
            "project:platform",
            ArenaScope::Project,
            Some(DomainId::Architecture),
            50.0,
        );
        cluster.ingest_summary(&mobile_graph.distill_summary(ArenaScope::Project));
        cluster.ingest_summary(&auth_graph.distill_summary(ArenaScope::Project));
        cluster.ingest_summary(&web_graph.distill_summary(ArenaScope::Project));

        assert!(cluster.artifacts.iter().all(|a| {
            !a.label.contains("session.ts")
                && !a.label.contains("SessionClient.kt")
                && !a.label.contains("auth_internal.rs")
        }));

        let slice = cluster
            .slice_bottleneck()
            .expect("Level-2 Project cluster must detect cross-repo BoundaryShockwave");
        assert!(matches!(
            slice.churn_signature,
            ChurnSignature::BoundaryShockwave {
                ref source_contract_id,
                ref impacted_downstream_ids,
            } if source_contract_id == "art_shared_token_schema" && impacted_downstream_ids.len() == 2
        ));
    }

    #[test]
    fn test_work_environment_detects_cross_project_oscillation_without_leaf_bloat() {
        let mut core_sprint_1 = IntentExecutionGraph::with_arena(
            "project:core_platform",
            ArenaScope::Project,
            Some(DomainId::Overdrive),
            50.0,
        );
        commit_delta(
            &mut core_sprint_1,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "intent_late_deploy".into(),
                    label: "Late-night auth hotfix".into(),
                    domain_slot: DomainId::Overdrive,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_work_secret_file".into(),
                    label: "services/billing/internal_hotfix.rs".into(),
                    role: ArtifactRole::InternalImplementation,
                    accumulated_churn: 60.0,
                    mean_convergence_eta: 0.25,
                    last_touched_at: 1_000,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        core_sprint_1.record_session_delta(SessionTrajectoryDelta {
            session_id: "core_sprint_1".into(),
            timestamp_utc: 1_000,
            active_intent_id: "intent_late_deploy".into(),
            touched_artifact_ids: vec!["art_work_secret_file".into()],
            boundary_churn: 0.0,
            leaf_churn: 60.0,
            verification_outcome: InvariantStatus::UnverifiedChurn,
            session_eta: 0.25,
            ..Default::default()
        });

        let mut infra_block = IntentExecutionGraph::with_arena(
            "project:reliability",
            ArenaScope::Project,
            Some(DomainId::Maintenance),
            50.0,
        );
        commit_delta(
            &mut infra_block,
            GraphDelta {
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_slo_stability".into(),
                    scope_id: "project:reliability".into(),
                    statement: "Preserve 99.95% SLO and zero unverified schema shifts".into(),
                    linked_intent_ids: vec!["intent_slo_guard".into()],
                    linked_artifact_ids: vec!["art_slo_cfg".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.50,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_intents: vec![IntentNode {
                    intent_id: "intent_slo_guard".into(),
                    label: "SLO Baseline Guard".into(),
                    domain_slot: DomainId::Maintenance,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_slo_cfg".into(),
                    label: "infra/slo/alert_rules.yaml".into(),
                    role: ArtifactRole::InternalImplementation,
                    accumulated_churn: 10.0,
                    mean_convergence_eta: 0.85,
                    last_touched_at: 2_000,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        infra_block.record_session_delta(SessionTrajectoryDelta {
            session_id: "infra_session_1".into(),
            timestamp_utc: 2_000,
            active_intent_id: "intent_slo_guard".into(),
            touched_artifact_ids: vec!["art_slo_cfg".into()],
            boundary_churn: 0.0,
            leaf_churn: 10.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.85,
            ..Default::default()
        });

        let mut core_sprint_2 = core_sprint_1.clone();
        core_sprint_2.record_session_delta(SessionTrajectoryDelta {
            session_id: "core_sprint_2".into(),
            timestamp_utc: 3_000,
            active_intent_id: "intent_late_deploy".into(),
            touched_artifact_ids: vec!["art_work_secret_file".into()],
            boundary_churn: 0.0,
            leaf_churn: 55.0,
            verification_outcome: InvariantStatus::UnverifiedChurn,
            session_eta: 0.22,
            ..Default::default()
        });

        let mut env_graph = IntentExecutionGraph::with_arena(
            "env_engineering",
            ArenaScope::MetaFederation,
            None,
            50.0,
        );
        env_graph.ingest_summary(&core_sprint_1.distill_summary(ArenaScope::Project));
        env_graph.ingest_summary(&infra_block.distill_summary(ArenaScope::Project));
        env_graph.ingest_summary(&core_sprint_2.distill_summary(ArenaScope::Project));

        assert!(env_graph
            .artifacts
            .iter()
            .all(|a| !a.label.contains("internal_hotfix.rs")
                && !a.label.contains("alert_rules.yaml")));
        assert!(env_graph
            .intents
            .iter()
            .all(|i| !i.label.contains("Late-night auth hotfix")
                && !i.label.contains("SLO Baseline Guard")));

        let slo_thesis = env_graph
            .theses
            .iter()
            .find(|t| t.thesis_id == "thesis_slo_stability")
            .expect("exported SLO thesis must exist in MetaFederation graph");
        assert!(
            slo_thesis.crystallization_score < 0.50,
            "expected fractured SLO thesis Theta < 0.50, got {}",
            slo_thesis.crystallization_score
        );
        assert!(slo_thesis.contradiction_count > 0);

        let env_slice = env_graph
            .slice_bottleneck()
            .expect("MetaFederation must surface OscillatingConflict across projects");
        assert!(matches!(
            env_slice.churn_signature,
            ChurnSignature::OscillatingConflict {
                ref conflicting_intent_a,
                ref conflicting_intent_b,
                ref contested_artifact_id,
            } if conflicting_intent_a == "intent:project:core_platform"
                && conflicting_intent_b == "intent:project:reliability"
                && contested_artifact_id == FEDERATION_EQUILIBRIUM_CONTRACT_ID
        ));
    }

    #[test]
    fn test_project_reingest_empty_trajectories_updates_proxy_metrics() {
        let mut repo = IntentExecutionGraph::with_arena(
            "repo_direct_delta",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            50.0,
        );
        commit_delta(
            &mut repo,
            GraphDelta {
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "a1".into(),
                    label: "src/lib.rs".into(),
                    accumulated_churn: 12.0,
                    mean_convergence_eta: 0.90,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );

        let mut project =
            IntentExecutionGraph::with_arena("project:platform", ArenaScope::Project, None, 50.0);
        project.ingest_summary(&repo.distill_summary(ArenaScope::Project));

        commit_delta(
            &mut repo,
            GraphDelta {
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "a1".into(),
                    label: "src/lib.rs".into(),
                    accumulated_churn: 42.0,
                    mean_convergence_eta: 0.30,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        project.ingest_summary(&repo.distill_summary(ArenaScope::Project));

        let proxy = project
            .artifacts
            .iter()
            .find(|a| a.artifact_id == "arena:repo_direct_delta")
            .expect("proxy artifact present");
        assert!((proxy.accumulated_churn - 54.0).abs() < 1e-4);
        assert!((proxy.mean_convergence_eta - 0.30).abs() < 1e-4);
    }

    #[test]
    fn test_recursive_four_layer_session_repo_project_environment_rollup() {
        assert_eq!(ArenaScope::Session.level(), 0);
        assert_eq!(
            ArenaScope::Session.parent_scope(),
            Some(ArenaScope::Repository)
        );
        assert_eq!(
            ArenaScope::Repository.parent_scope(),
            Some(ArenaScope::Project)
        );
        assert_eq!(
            ArenaScope::Project.parent_scope(),
            Some(ArenaScope::MetaFederation)
        );
        assert_eq!(ArenaScope::MetaFederation.parent_scope(), None);
        assert_eq!(ArenaScope::from_key("session"), Some(ArenaScope::Session));
        assert_eq!(
            ArenaScope::from_key("repository"),
            Some(ArenaScope::Repository)
        );
        assert_eq!(ArenaScope::from_key("project"), Some(ArenaScope::Project));
        assert_eq!(
            ArenaScope::from_key("work_environment"),
            Some(ArenaScope::MetaFederation)
        );

        // L0: Session inside repo_api
        let mut session = IntentExecutionGraph::with_arena(
            "sess_01",
            ArenaScope::Session,
            Some(DomainId::Implementation),
            15.0,
        )
        .with_parent("repo_api");
        commit_delta(
            &mut session,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "repo_api".into(),
                    upstream_contract_dependencies: vec![],
                }],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "th_api_v1".into(),
                    scope_id: "repo_api".into(),
                    statement: "REST pagination cursor remains opaque base64".into(),
                    linked_intent_ids: vec!["intent_cursor".into()],
                    linked_artifact_ids: vec!["art_api_contract".into(), "art_cursor_impl".into()],
                    contradiction_count: 0,
                    crystallization_score: 0.60,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_intents: vec![IntentNode {
                    intent_id: "intent_cursor".into(),
                    label: "Implement Cursor Pagination".into(),
                    domain_slot: DomainId::Implementation,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "art_api_contract".into(),
                        label: "openapi/cursor.yaml".into(),
                        role: ArtifactRole::BoundaryContract,
                        scope_id: Some("repo_api".into()),
                        linked_intent_ids: vec!["intent_cursor".into()],
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "art_cursor_impl".into(),
                        label: "src/cursor_internal.rs".into(),
                        role: ArtifactRole::InternalImplementation,
                        scope_id: Some("repo_api".into()),
                        linked_intent_ids: vec!["intent_cursor".into()],
                        ..Default::default()
                    },
                ],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_cursor".into(),
                    label: "cargo test cursor".into(),
                    linked_artifact_id: "art_cursor_impl".into(),
                    status: VerificationStatus::Untested,
                    last_run_at: 0,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        session.record_session_delta(SessionTrajectoryDelta {
            session_id: "sess_01".into(),
            timestamp_utc: 1_000,
            active_intent_id: "intent_cursor".into(),
            touched_artifact_ids: vec!["art_cursor_impl".into()],
            boundary_churn: 0.0,
            leaf_churn: 22.0,
            verification_outcome: InvariantStatus::UnverifiedChurn,
            session_eta: 0.30,
            ..Default::default()
        });

        // L1: Repository ingests L0 Session preserving exact file-level leaf artifacts
        let mut repo = IntentExecutionGraph::with_arena(
            "repo_api",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            15.0,
        )
        .with_parent("project_backend");
        repo.ingest_summary(&session.distill_summary(ArenaScope::Repository));
        assert!(repo
            .artifacts
            .iter()
            .any(|a| a.artifact_id == "art_cursor_impl"));
        assert!(repo
            .verifications
            .iter()
            .any(|v| v.verification_id == "ver_cursor"));
        let repo_bn = repo
            .slice_bottleneck()
            .expect("Repository must preserve Session unverified leaf bottleneck");
        assert_eq!(repo_bn.artifact_label, "src/cursor_internal.rs");

        // L2: Project ingests L1 Repository stripping leaf implementation files
        let mut project = IntentExecutionGraph::with_arena(
            "project_backend",
            ArenaScope::Project,
            Some(DomainId::Architecture),
            15.0,
        )
        .with_parent("env_work");
        project.ingest_summary(&repo.distill_summary(ArenaScope::Project));
        assert!(project
            .artifacts
            .iter()
            .all(|a| a.artifact_id != "art_cursor_impl"));
        assert!(project
            .artifacts
            .iter()
            .any(|a| a.artifact_id == "art_api_contract"));
        assert!(project
            .artifacts
            .iter()
            .any(|a| a.artifact_id == "arena:repo_api"));

        // L3: MetaFederation ingests L2 Project without leaf bloat
        let mut env =
            IntentExecutionGraph::with_arena("env_work", ArenaScope::MetaFederation, None, 15.0);
        env.ingest_summary(&project.distill_summary(ArenaScope::MetaFederation));
        assert!(env
            .artifacts
            .iter()
            .all(|a| a.artifact_id != "art_cursor_impl"));
        assert!(env
            .artifacts
            .iter()
            .any(|a| a.artifact_id == FEDERATION_EQUILIBRIUM_CONTRACT_ID));
        assert!(!env.theses.is_empty());
    }

    #[test]
    fn test_canonical_symbolic_digest_is_sha256_and_order_independent() {
        let mut g1 = IntentExecutionGraph::with_arena(
            "repo_a",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            10.0,
        );
        commit_delta(
            &mut g1,
            GraphDelta {
                upserted_intents: vec![
                    IntentNode {
                        intent_id: "i1".to_string(),
                        label: "First".to_string(),
                        domain_slot: DomainId::Architecture,
                        lifecycle_state: IntentLifecycleState::StrictContract,
                        ..Default::default()
                    },
                    IntentNode {
                        intent_id: "i2".to_string(),
                        label: "Second".to_string(),
                        domain_slot: DomainId::Verification,
                        lifecycle_state: IntentLifecycleState::Fulfilled,
                        ..Default::default()
                    },
                ],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "a1".to_string(),
                        label: "src/one.rs".to_string(),
                        role: ArtifactRole::InternalImplementation,
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "a2".to_string(),
                        label: "src/two.rs".to_string(),
                        role: ArtifactRole::BoundaryContract,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );

        let mut g2 = IntentExecutionGraph::with_arena(
            "repo_a",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            10.0,
        );
        commit_delta(
            &mut g2,
            GraphDelta {
                upserted_intents: vec![
                    IntentNode {
                        intent_id: "i2".to_string(),
                        label: "Second".to_string(),
                        domain_slot: DomainId::Verification,
                        lifecycle_state: IntentLifecycleState::Fulfilled,
                        ..Default::default()
                    },
                    IntentNode {
                        intent_id: "i1".to_string(),
                        label: "First".to_string(),
                        domain_slot: DomainId::Architecture,
                        lifecycle_state: IntentLifecycleState::StrictContract,
                        ..Default::default()
                    },
                ],
                upserted_artifacts: vec![
                    ArtifactNode {
                        artifact_id: "a2".to_string(),
                        label: "src/two.rs".to_string(),
                        role: ArtifactRole::BoundaryContract,
                        ..Default::default()
                    },
                    ArtifactNode {
                        artifact_id: "a1".to_string(),
                        label: "src/one.rs".to_string(),
                        role: ArtifactRole::InternalImplementation,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );

        assert_eq!(
            g1.canonical_symbolic_digest(),
            g2.canonical_symbolic_digest()
        );
        assert_eq!(g1.compute_state_hash(), g1.canonical_symbolic_digest());
        assert_ne!(g1.canonical_symbolic_digest(), [0u8; 32]);
    }

    #[test]
    fn test_commit_authority_rejects_stale_and_invalid_candidates() {
        let mut graph = IntentExecutionGraph::new(10.0);
        let empty_proposer = CandidateGraphDelta::new("", 100, GraphDelta::default());
        assert_eq!(
            CommitAuthority::verify(&graph, empty_proposer, 100),
            Err(GraphCommitError::EmptyProposerId)
        );

        let initial_digest = graph.canonical_symbolic_digest();
        let stale_candidate = CandidateGraphDelta::new("agent", 100, GraphDelta::default())
            .with_expected_parent([0xAAu8; 32]);
        assert!(matches!(
            CommitAuthority::verify(&graph, stale_candidate, 100),
            Err(GraphCommitError::ParentDigestMismatch { .. })
        ));

        let neg_churn = CandidateGraphDelta::new(
            "agent",
            100,
            GraphDelta {
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "a_bad".to_string(),
                    accumulated_churn: -1.0,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        assert!(matches!(
            CommitAuthority::verify(&graph, neg_churn, 100),
            Err(GraphCommitError::InvalidDelta(_))
        ));

        // Verify TOCTOU check inside IntentExecutionGraph::commit
        let pending = CommitAuthority::verify(
            &graph,
            CandidateGraphDelta::new("agent_1", 101, GraphDelta::default())
                .with_expected_parent(initial_digest),
            101,
        )
        .expect("verify pending");

        commit_delta(
            &mut graph,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "i_race".to_string(),
                    label: "Concurrent change".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );

        assert!(matches!(
            graph.commit(pending),
            Err(GraphCommitError::ParentDigestMismatch { .. })
        ));
    }

    #[test]
    fn test_distill_summary_scrubs_leaf_bottleneck_label() {
        let mut repo = IntentExecutionGraph::with_arena(
            "repo_secret",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            5.0,
        );
        commit_delta(
            &mut repo,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "i_impl".to_string(),
                    label: "Refactor Engine".to_string(),
                    domain_slot: DomainId::Implementation,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "src/secret_leaf_impl.rs".to_string(),
                    label: "src/secret_leaf_impl.rs".to_string(),
                    linked_intent_ids: vec!["i_impl".to_string()],
                    role: ArtifactRole::InternalImplementation,
                    accumulated_churn: 25.0,
                    mean_convergence_eta: 0.25,
                    last_touched_at: 1_760_000_050,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );

        let summary = repo.distill_summary(ArenaScope::Project);
        let bottleneck = summary
            .active_bottleneck
            .as_ref()
            .expect("active bottleneck");
        assert_eq!(bottleneck.artifact_label, "arena:repo_secret");
        assert!(!alloc::format!("{summary:?}").contains("secret_leaf_impl.rs"));
    }
}
