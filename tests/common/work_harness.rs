#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use mod_exocortex::{
    recover_or_release_all_locks, ActionKind, ActionVerdict, ActorActionProposal, ArtifactLease,
    ExocortexConfig, ExocortexDirective, ExocortexDriver, ExocortexHost, WorkstationArenaDriver,
};
use mod_sensory_ingest::{
    DailyClaimLedger, FreeformNoteChannel, NoteBatchReconciler, NoteReconciliationReport,
    ProofAttachmentChannel, ProofVerificationResult, ProofVerifier, DEFAULT_PROOF_MAX_AGE_SECS,
};
use sha2::{Digest, Sha256};
use symbiote_core::{
    ArenaScope, ArtifactNode, ArtifactRole, DomainId, GraphDelta, IngestError,
    IntentExecutionGraph, IntentLifecycleState, IntentNode, InvariantStatus, ProjectScopeNode,
    ProofKind, SessionTrajectoryDelta, ThesisNode, VerificationNode, VerificationStatus,
};
use symbiote_semantic_provider::AdaptiveSemanticProvider;
use tempfile::TempDir;
use uuid::Uuid;

/// Deterministic virtual UTC clock replacing all wall-clock dependencies in tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualClock {
    pub now_utc: u64,
}

impl Default for VirtualClock {
    fn default() -> Self {
        Self {
            now_utc: 1_700_000_000,
        }
    }
}

impl VirtualClock {
    pub fn new(initial_utc: u64) -> Self {
        Self {
            now_utc: initial_utc,
        }
    }

    pub fn advance_secs(&mut self, secs: u64) -> u64 {
        self.now_utc = self.now_utc.saturating_add(secs);
        self.now_utc
    }

    pub fn advance_hours(&mut self, hours: u64) -> u64 {
        self.advance_secs(hours.saturating_mul(3_600))
    }
}

/// Reusable, deterministic cross-platform E2E governance harness.
pub struct WorkScenarioHarness {
    temp_dir: TempDir,
    config: ExocortexConfig,
    pub clock: VirtualClock,
    pub graph: IntentExecutionGraph,
    pub ledger: DailyClaimLedger,
    pub note_channel: FreeformNoteChannel,
    pub provider: AdaptiveSemanticProvider,
    pub host: ExocortexHost,
    pub last_directive: Option<ExocortexDirective>,
}

impl WorkScenarioHarness {
    pub fn new(churn_threshold: f32) -> Self {
        let temp_dir = TempDir::new().expect("create temporary workspace directory");
        let root = temp_dir.path().to_path_buf();
        let config = ExocortexConfig {
            default_churn_budget: churn_threshold,
            ..ExocortexConfig::default()
        };
        let driver = WorkstationArenaDriver::with_workspace_root(root);
        let host = ExocortexHost::new(config.clone(), driver);
        let graph = IntentExecutionGraph::with_arena(
            "repo_e2e_harness",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            churn_threshold,
        );

        Self {
            temp_dir,
            config,
            clock: VirtualClock::default(),
            graph,
            ledger: DailyClaimLedger::new(),
            note_channel: FreeformNoteChannel::in_memory(),
            provider: AdaptiveSemanticProvider::heuristic_only(),
            host,
            last_directive: None,
        }
    }

    pub fn workspace_root(&self) -> &Path {
        self.temp_dir.path()
    }

    pub fn advance_hours(&mut self, hours: u64) -> u64 {
        self.clock.advance_hours(hours)
    }

    pub fn advance_secs(&mut self, secs: u64) -> u64 {
        self.clock.advance_secs(secs)
    }

    pub fn create_workspace_file(&self, rel_path: &str, contents: &str) -> PathBuf {
        let mut full = self.workspace_root().to_path_buf();
        for seg in rel_path.replace('\\', "/").split('/') {
            if !seg.is_empty() && seg != "." {
                full.push(seg);
            }
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent directories");
        }
        fs::write(&full, contents).expect("write workspace file");
        full
    }

    pub fn register_project_scope(&mut self, scope_id: &str, upstream_deps: &[&str]) {
        mod_exocortex::commit_graph_delta(
            &mut self.graph,
            "test",
            0,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: scope_id.to_string(),
                    upstream_contract_dependencies: upstream_deps
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
    }

    pub fn declare_intent(
        &mut self,
        intent_id: &str,
        label: &str,
        domain: DomainId,
        lifecycle: IntentLifecycleState,
    ) {
        mod_exocortex::commit_graph_delta(
            &mut self.graph,
            "test",
            0,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: intent_id.to_string(),
                    label: label.to_string(),
                    domain_slot: domain,
                    deadline_window_active: matches!(
                        lifecycle,
                        IntentLifecycleState::StrictContract
                    ),
                    lifecycle_state: lifecycle,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
    }

    pub fn register_artifact(
        &mut self,
        artifact_id: &str,
        rel_path: &str,
        role: ArtifactRole,
        scope_id: Option<&str>,
        linked_intents: &[&str],
    ) {
        mod_exocortex::commit_graph_delta(
            &mut self.graph,
            "test",
            0,
            GraphDelta {
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: artifact_id.to_string(),
                    label: rel_path.replace('\\', "/"),
                    linked_intent_ids: linked_intents.iter().map(|s| (*s).to_string()).collect(),
                    role,
                    scope_id: scope_id.map(ToString::to_string),
                    last_touched_at: self.clock.now_utc,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
    }

    pub fn register_verification(
        &mut self,
        verification_id: &str,
        label: &str,
        linked_artifact_id: &str,
    ) {
        mod_exocortex::commit_graph_delta(
            &mut self.graph,
            "test",
            0,
            GraphDelta {
                upserted_verifications: vec![VerificationNode {
                    verification_id: verification_id.to_string(),
                    label: label.to_string(),
                    linked_artifact_id: linked_artifact_id.to_string(),
                    status: VerificationStatus::Untested,
                    last_run_at: 0,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
    }

    pub fn declare_invariant(
        &mut self,
        thesis_id: &str,
        scope_id: &str,
        statement: &str,
        linked_intents: &[&str],
        linked_artifacts: &[&str],
        initial_theta: f32,
    ) {
        mod_exocortex::commit_graph_delta(
            &mut self.graph,
            "test",
            0,
            GraphDelta {
                upserted_theses: vec![ThesisNode {
                    thesis_id: thesis_id.to_string(),
                    scope_id: scope_id.to_string(),
                    statement: statement.to_string(),
                    linked_intent_ids: linked_intents.iter().map(|s| (*s).to_string()).collect(),
                    linked_artifact_ids: linked_artifacts
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    contradiction_count: 0,
                    crystallization_score: initial_theta,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
    }

    pub fn ingest_spec_or_note(
        &mut self,
        doc_uri: &str,
        markdown: &str,
    ) -> Option<NoteReconciliationReport> {
        self.note_channel
            .push_note_batch(doc_uri, markdown, self.clock.now_utc);
        let envelopes = self
            .note_channel
            .drain_envelopes_at(self.clock.now_utc)
            .expect("drain freeform note envelopes");
        let first = envelopes.into_iter().next()?;
        let report = NoteBatchReconciler::reconcile_freeform_note(
            &first,
            &mut self.ledger,
            &mut self.graph,
            &self.provider,
        )
        .expect("reconcile freeform note");
        Some(report)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn simulate_file_edits(
        &mut self,
        session_id: &str,
        active_intent_id: &str,
        artifact_ids: &[&str],
        boundary_churn: f32,
        leaf_churn: f32,
        outcome: InvariantStatus,
        session_eta: f32,
    ) {
        self.graph.record_session_delta(SessionTrajectoryDelta {
            session_id: session_id.to_string(),
            timestamp_utc: self.clock.now_utc,
            active_intent_id: active_intent_id.to_string(),
            touched_artifact_ids: artifact_ids.iter().map(|s| (*s).to_string()).collect(),
            boundary_churn,
            leaf_churn,
            verification_outcome: outcome,
            session_eta,
            ..Default::default()
        });
    }

    pub fn tick(&mut self, recent_eta: f32) -> ExocortexDirective {
        let (directive, _) = self
            .host
            .tick_and_realize(self.clock.now_utc, &self.graph, recent_eta, None)
            .expect("tick_and_realize succeeds");
        self.last_directive = Some(directive.clone());
        directive
    }

    pub fn propose_agent_action(
        &mut self,
        actor_id: &str,
        action_kind: ActionKind,
        target_artifact_id: Option<&str>,
        target_verification_id: Option<&str>,
        estimated_magnitude: f32,
    ) -> ActionVerdict {
        let directive = match &self.last_directive {
            Some(d) => d.clone(),
            None => self.tick(self.graph.mean_convergence_eta()),
        };
        let proposal = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: actor_id.to_string(),
            action_kind,
            target_artifact_id: target_artifact_id.map(ToString::to_string),
            target_verification_id: target_verification_id.map(ToString::to_string),
            estimated_magnitude,
        };
        self.host
            .workstation
            .on_actor_proposal(&proposal, &directive, &self.graph)
    }

    pub fn run_verified_test_receipt(
        &mut self,
        target_hint: &str,
        receipt_payload: &[u8],
    ) -> Result<ProofVerificationResult, IngestError> {
        let mut channel = ProofAttachmentChannel::default();
        let mut meta = BTreeMap::new();
        meta.insert("timestamp_utc".to_string(), self.clock.now_utc.to_string());
        channel.stage_raw_bytes(
            target_hint,
            ProofKind::AutomatedTestReceipt,
            receipt_payload,
            self.clock.now_utc,
            meta,
        );
        let envelopes = mod_sensory_ingest::IngestionChannel::drain_envelopes(&mut channel)?;
        let env = &envelopes[0];
        ProofVerifier::attach_proof_at(
            env,
            &mut self.graph,
            &mut self.ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
            self.clock.now_utc,
        )
    }

    pub fn acquire_artifact_lease(
        &mut self,
        artifact_id: &str,
        actor_id: &str,
        ttl_seconds: u64,
    ) -> Result<ArtifactLease, String> {
        self.host.workstation.acquire_artifact_lease(
            artifact_id,
            actor_id,
            self.clock.now_utc,
            ttl_seconds,
        )
    }

    pub fn release_artifact_lease(&mut self, artifact_id: &str, actor_id: &str) -> bool {
        self.host
            .workstation
            .release_artifact_lease(artifact_id, actor_id)
    }

    pub fn simulate_daemon_crash_and_recover(&mut self) -> Vec<PathBuf> {
        // Simulate abrupt daemon termination by recreating host without releasing locks,
        // then invoking crash recovery against the workspace lock manifest.
        let root = self.workspace_root().to_path_buf();
        let unlocked = recover_or_release_all_locks(&root).expect("recover_or_release_all_locks");
        self.host = ExocortexHost::new(
            self.config.clone(),
            WorkstationArenaDriver::with_workspace_root(root),
        );
        self.last_directive = None;
        unlocked
    }

    pub fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

impl Drop for WorkScenarioHarness {
    fn drop(&mut self) {
        let _ = recover_or_release_all_locks(self.workspace_root());
    }
}
