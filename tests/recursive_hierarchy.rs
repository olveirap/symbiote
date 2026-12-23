use mod_exocortex::{save_project_graph_bin, CrossProjectDriftKind, FederatedConsensusEngine};
use std::fs;
use symbiote_core::{
    uuid::Uuid, ArenaScope, ArtifactNode, ArtifactRole, DomainId, GraphDelta, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, InvariantStatus, ProjectScopeNode, SessionTrajectoryDelta,
    ThesisNode, VerificationNode, VerificationStatus,
};

#[test]
fn recursive_four_layer_federation_distills_session_repo_project_environment() {
    let mut session = IntentExecutionGraph::with_arena(
        "sess_oauth_fix",
        ArenaScope::Session,
        Some(DomainId::Implementation),
        20.0,
    )
    .with_parent("repo_auth_service");
    mod_exocortex::commit_graph_delta(
        &mut session,
        "test",
        0,
        GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "intent_pkce_fix".to_string(),
                label: "Fix PKCE verifier rotation".to_string(),
                domain_slot: DomainId::Implementation,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_pkce_rs".to_string(),
                label: "src/oauth/pkce.rs".to_string(),
                linked_intent_ids: vec!["intent_pkce_fix".to_string()],
                role: ArtifactRole::InternalImplementation,
                accumulated_churn: 24.0,
                mean_convergence_eta: 0.45,
                last_touched_at: 1_000,
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_pkce".to_string(),
                label: "cargo test pkce".to_string(),
                linked_artifact_id: "art_pkce_rs".to_string(),
                status: VerificationStatus::Passing,
                last_run_at: 1_000,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    session.record_session_delta(SessionTrajectoryDelta {
        session_id: "sess_oauth_fix".to_string(),
        timestamp_utc: 1_000,
        active_intent_id: "intent_pkce_fix".to_string(),
        touched_artifact_ids: vec!["art_pkce_rs".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 24.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.85,
        ..Default::default()
    });

    let mut auth_repo = IntentExecutionGraph::with_arena(
        "repo_auth_service",
        ArenaScope::Repository,
        Some(DomainId::Architecture),
        40.0,
    )
    .with_parent("proj_identity_platform");
    mod_exocortex::commit_graph_delta(
        &mut auth_repo,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_auth_service".to_string(),
                upstream_contract_dependencies: vec![],
            }],
            upserted_theses: vec![ThesisNode {
                thesis_id: "thesis_token_contract".to_string(),
                scope_id: "repo_auth_service".to_string(),
                statement: "Token claims remain backward compatible".to_string(),
                linked_intent_ids: vec!["intent_token_api".to_string()],
                linked_artifact_ids: vec!["art_token_proto".to_string()],
                contradiction_count: 0,
                crystallization_score: 0.72,
                baseline_scope: Default::default(),
                inherits_from_thesis_id: None,
                ..Default::default()
            }],
            upserted_artifacts: vec![
                ArtifactNode {
                    artifact_id: "art_token_proto".to_string(),
                    label: "proto/token.proto".to_string(),
                    role: ArtifactRole::BoundaryContract,
                    scope_id: Some("repo_auth_service".to_string()),
                    ..Default::default()
                },
                ArtifactNode {
                    artifact_id: "art_repo_internal".to_string(),
                    label: "src/secret_internal_pool.rs".to_string(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("repo_auth_service".to_string()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    auth_repo.record_session_delta(SessionTrajectoryDelta {
        session_id: "auth_contract_rev".to_string(),
        timestamp_utc: 1_100,
        active_intent_id: "intent_token_api".to_string(),
        touched_artifact_ids: vec!["art_token_proto".to_string()],
        boundary_churn: 12.0,
        leaf_churn: 0.0,
        verification_outcome: InvariantStatus::Verified,
        session_eta: 0.90,
        ..Default::default()
    });

    let mut web_repo = IntentExecutionGraph::with_arena(
        "repo_web_console",
        ArenaScope::Repository,
        Some(DomainId::Delivery),
        40.0,
    )
    .with_parent("proj_identity_platform");
    mod_exocortex::commit_graph_delta(
        &mut web_repo,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_web_console".to_string(),
                upstream_contract_dependencies: vec!["art_token_proto".to_string()],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_web_auth".to_string(),
                label: "src/auth.ts".to_string(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("repo_web_console".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    web_repo.record_session_delta(SessionTrajectoryDelta {
        session_id: "web_regression".to_string(),
        timestamp_utc: 1_200,
        active_intent_id: "intent_web_login".to_string(),
        touched_artifact_ids: vec!["art_web_auth".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 8.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.12,
        ..Default::default()
    });

    let mut cli_repo = IntentExecutionGraph::with_arena(
        "repo_cli_client",
        ArenaScope::Repository,
        Some(DomainId::Delivery),
        40.0,
    )
    .with_parent("proj_identity_platform");
    mod_exocortex::commit_graph_delta(
        &mut cli_repo,
        "test",
        0,
        GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: "repo_cli_client".to_string(),
                upstream_contract_dependencies: vec!["art_token_proto".to_string()],
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art_cli_auth".to_string(),
                label: "src/cli_token.rs".to_string(),
                role: ArtifactRole::InternalImplementation,
                scope_id: Some("repo_cli_client".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    cli_repo.record_session_delta(SessionTrajectoryDelta {
        session_id: "cli_regression".to_string(),
        timestamp_utc: 1_250,
        active_intent_id: "intent_cli_login".to_string(),
        touched_artifact_ids: vec!["art_cli_auth".to_string()],
        boundary_churn: 0.0,
        leaf_churn: 6.0,
        verification_outcome: InvariantStatus::BrokenConstraint,
        session_eta: 0.14,
        ..Default::default()
    });

    let project = IntentExecutionGraph::with_arena(
        "proj_identity_platform",
        ArenaScope::Project,
        Some(DomainId::Architecture),
        60.0,
    )
    .with_parent("work_environment");

    let sess_summary = session.distill_summary(ArenaScope::Repository);
    let mut rolled_repo = auth_repo.clone();
    rolled_repo.ingest_summary(&sess_summary);
    assert!(rolled_repo
        .artifacts
        .iter()
        .any(|a| a.label == "src/oauth/pkce.rs"));

    let mut engine = FederatedConsensusEngine::new();
    engine.mount_session("sess_oauth_fix", "repo_auth_service", session);
    engine.mount_repository("repo_auth_service", "proj_identity_platform", auth_repo);
    engine.mount_repository("repo_web_console", "proj_identity_platform", web_repo);
    engine.mount_repository("repo_cli_client", "proj_identity_platform", cli_repo);
    engine.mount_project("proj_identity_platform", "work_environment", project);

    let report = engine.synchronize_and_evaluate();
    assert_eq!(report.session_count, 1);
    assert_eq!(report.repository_count, 3);
    assert_eq!(report.project_count, 1);
    assert_eq!(report.mounted_arena_count, 5);
    assert!(report
        .drift_warnings
        .iter()
        .any(|w| w.drift_kind == CrossProjectDriftKind::BoundaryShockwave));

    // Project and MetaFederation strip InternalImplementation leaf files from rolled-up summaries
    let proj_after = engine.arena_graph("proj_identity_platform").unwrap();
    assert!(proj_after
        .artifacts
        .iter()
        .all(|a| a.label != "src/secret_internal_pool.rs" && a.label != "src/oauth/pkce.rs"));
    assert!(report.layer_summaries.iter().any(|s| {
        s.arena_id == "proj_identity_platform"
            && s.exported_contracts
                .iter()
                .all(|a| a.label != "src/secret_internal_pool.rs" && a.label != "src/oauth/pkce.rs")
    }));

    let env_after = engine.work_environment_graph();
    assert_eq!(env_after.arena_scope, ArenaScope::MetaFederation);
    assert!(env_after
        .artifacts
        .iter()
        .all(|a| a.label != "src/secret_internal_pool.rs" && a.label != "src/oauth/pkce.rs"));
}

#[test]
fn discover_hierarchy_loads_sessions_repo_and_ancestor_project_bins() {
    let root = std::env::temp_dir().join(format!("symbiote_hier_{}", Uuid::new_v4()));
    let project_dir = root.join("proj_platform");
    let repo_dir = project_dir.join("repo_cli");
    let sessions_dir = repo_dir.join(".symbiote").join("sessions");
    fs::create_dir_all(&sessions_dir).unwrap();

    let proj_graph = IntentExecutionGraph::with_arena(
        "proj_platform",
        ArenaScope::Project,
        Some(DomainId::Architecture),
        40.0,
    );
    let repo_graph = IntentExecutionGraph::with_arena(
        "repo_cli",
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        25.0,
    )
    .with_parent("proj_platform");
    let sess_graph = IntentExecutionGraph::with_arena(
        "sess_1",
        ArenaScope::Session,
        Some(DomainId::Verification),
        15.0,
    )
    .with_parent("repo_cli");

    save_project_graph_bin(
        &proj_graph,
        &project_dir.join(".symbiote").join("project_graph.bin"),
    )
    .unwrap();
    save_project_graph_bin(
        &repo_graph,
        &repo_dir.join(".symbiote").join("project_graph.bin"),
    )
    .unwrap();
    save_project_graph_bin(&sess_graph, &sessions_dir.join("sess_1.bin")).unwrap();

    let mut engine = FederatedConsensusEngine::new();
    let mounted = engine.discover_hierarchy(&repo_dir).unwrap();
    assert_eq!(mounted, 3);

    let report = engine.synchronize_and_evaluate();
    assert_eq!(report.session_count, 1);
    assert_eq!(report.repository_count, 1);
    assert_eq!(report.project_count, 1);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn single_repository_has_no_duplicate_layer_summaries() {
    let mut repo_graph = IntentExecutionGraph::with_arena(
        "repo_solo",
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        25.0,
    );
    repo_graph.artifacts.push(ArtifactNode {
        artifact_id: "art_hooks".into(),
        label: "hooks/hooks.json".into(),
        role: ArtifactRole::BoundaryContract,
        ..Default::default()
    });

    let mut engine = FederatedConsensusEngine::new();
    engine.mount_repository("repo_solo", "default_project", repo_graph);

    let report = engine.synchronize_and_evaluate();
    assert_eq!(report.mounted_arena_count, 1);
    assert_eq!(report.repository_count, 1);
    assert_eq!(report.project_count, 1);

    let default_project_entries = report
        .layer_summaries
        .iter()
        .filter(|s| s.arena_id == "default_project")
        .count();
    assert_eq!(
        default_project_entries, 1,
        "expected unique default_project summary, got {}: {:?}",
        default_project_entries, report.layer_summaries
    );
}
