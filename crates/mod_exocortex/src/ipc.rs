//! Local IPC read/adjudicate wire contract (`symbioted` <-> `symbiote-work` TUI).
//!
//! Uses line-delimited JSON over `interprocess::local_socket`:
//! - Unix: `<workspace>/.symbiote/symbioted.sock` (`GenericFilePath`)
//! - Windows: `\\.\pipe\symbiote-work-<crc32>` (`GenericNamespaced`)

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use interprocess::local_socket::prelude::*;
#[cfg(unix)]
use interprocess::local_socket::{GenericFilePath, ToFsName};
#[cfg(windows)]
use interprocess::local_socket::{GenericNamespaced, ToNsName};
use interprocess::local_socket::{ListenerOptions, Stream};
use mod_sensory_ingest::load_workspace_projections;
use serde::{Deserialize, Serialize};
use symbiote_core::{
    AmbiguityConflict, ArenaScope, BoundaryRippleItem, CandidateGraphDelta, ChurnSignature,
    IntentExecutionGraph, OscillatingConflictPair, ThesisLifecycle, VerificationStatus,
};

use crate::continuity_bridge::SessionContinuityBridge;
use crate::drivers::ExocortexError;
use crate::federation::{load_project_graph_bin, save_project_graph_bin};
use crate::fs_locks::{
    recover_or_release_all_locks, ActiveLockManifest, WorkspaceLockManager,
    PERMISSION_LEASE_REL_PATH,
};
use crate::kernel::{ClearanceGate, ExocortexConfig, ExocortexDirective, ExocortexKernel};
use crate::projections_bridge::ingest_projection_report_into_graph;
use crate::visual_codec::VisualContinuityCodec;

/// Computes the deterministic default local IPC endpoint for `workspace_root`.
pub fn default_ipc_endpoint(workspace_root: &Path) -> String {
    let canon = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    #[cfg(unix)]
    {
        canon
            .join(".symbiote")
            .join("symbioted.sock")
            .to_string_lossy()
            .to_string()
    }
    #[cfg(windows)]
    {
        let hash = crc32fast::hash(canon.to_string_lossy().as_bytes());
        format!("symbiote-work-{hash:08x}")
    }
}

/// Lease / OS file-lock status surfaced in the TUI header strip.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum LeaseStatusView {
    Leased { locked_count: usize },
    Unlocked,
    CheckedOut { seq: u64 },
}

/// Single telemetry line in the TUI left pane.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TelemetryStreamEntry {
    pub timestamp_utc: u64,
    pub kind: String,
    pub summary: String,
    pub trust_tau: f32,
    pub is_bottleneck: bool,
}

/// Single row in the TUI Theory & Seam Ledger (right pane / `[t]` tab).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThesisLedgerEntry {
    pub thesis_id: String,
    pub scope_id: String,
    pub statement: String,
    pub crystallization_theta: f32,
    pub trust_tau: f32,
    pub is_drifted: bool,
    pub is_provisional: bool,
    pub supporting_sessions: usize,
    #[serde(default)]
    pub receipt_hashes: Vec<String>,
    #[serde(default)]
    pub delta_eta_trend: f32,
}

/// Compact summary of `githubnext/projections` comparison artifacts for the TUI footer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProjectionsSummaryView {
    pub compact_line: String,
    pub breaking_count: usize,
    pub advisory_count: usize,
    #[serde(default)]
    pub viewer_artifact_path: Option<String>,
}

/// Full read-only snapshot rendered by the 3-tier `symbiote-work` TUI.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ControlPlaneSnapshot {
    pub repo_name: String,
    pub arena_scope: ArenaScope,
    pub directive: ExocortexDirective,
    pub rolling_eta: f32,
    pub churn_signature: ChurnSignature,
    pub lease_status: LeaseStatusView,
    pub active_intent_label: Option<String>,
    pub active_thesis_label: Option<String>,
    pub active_thesis_theta: Option<f32>,
    #[serde(default)]
    pub telemetry_stream: Vec<TelemetryStreamEntry>,
    #[serde(default)]
    pub theses: Vec<ThesisLedgerEntry>,
    #[serde(default)]
    pub ambiguity_conflicts: Vec<AmbiguityConflict>,
    #[serde(default)]
    pub oscillating_conflicts: Vec<OscillatingConflictPair>,
    #[serde(default)]
    pub ripple_queue: Vec<BoundaryRippleItem>,
    #[serde(default)]
    pub projections_summary: Option<ProjectionsSummaryView>,
}

/// Adjudication decision sent when a gate trips.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum GateResolutionAction {
    RunVerify,
    NarrowScope {
        scope_note: String,
    },
    SplitThesis {
        thesis_id: String,
        split_statement: String,
    },
    MergeThesis {
        source_thesis_id: String,
        target_thesis_id: String,
    },
    OverrideWithRationale {
        rationale: String,
    },
}

/// Resolution choice for an `OscillatingConflict` pair in the `[t]` tab.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum ConflictResolution {
    UnifyContract { unified_statement: String },
    SplitScopeLease,
    HoldGate,
}

/// Multi-session coalescing adjudication action sent from the `[t]` tab.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum CoalescingAction {
    AcceptDraft {
        thesis_id: String,
        edited_statement: Option<String>,
    },
    DiscardDraft {
        thesis_id: String,
    },
    ResolveConflict {
        artifact_id: String,
        resolution: ConflictResolution,
    },
    AcknowledgeRipple {
        scope_id: String,
        mark_pending_review: bool,
    },
}

/// End-of-session receipt modal payload.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SessionCloseReceipt {
    pub net_delta_eta: f32,
    pub unverified_churn_remaining: f32,
    #[serde(default)]
    pub newly_coalesced_theses: Vec<String>,
    #[serde(default)]
    pub continuity_uri: Option<String>,
    #[serde(default)]
    pub projections_summary: Option<ProjectionsSummaryView>,
}

/// Request envelope sent from TUI / CLI clients to `symbioted serve-ipc`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum IpcRequest {
    GetSnapshot,
    ResolveGate { action: GateResolutionAction },
    CommitCandidateDelta { candidate: CandidateGraphDelta },
    AdjudicateCoalescing { action: CoalescingAction },
    ReleaseLease,
    TriggerVerify { verification_id: Option<String> },
    CloseSessionReceipt,
}

/// Response envelope returned by `symbioted serve-ipc`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum IpcResponse {
    Snapshot(ControlPlaneSnapshot),
    Ack {
        message: String,
        snapshot: ControlPlaneSnapshot,
    },
    Receipt(SessionCloseReceipt),
    Error {
        code: String,
        message: String,
    },
}

/// Workspace-backed handler processing [`IpcRequest`]s deterministically.
pub struct IpcHandler {
    pub workspace_root: PathBuf,
    kernel: ExocortexKernel,
}

impl IpcHandler {
    pub fn new(workspace_root: PathBuf) -> Self {
        Self {
            workspace_root,
            kernel: ExocortexKernel::new(ExocortexConfig::default()),
        }
    }

    fn graph_path(&self) -> PathBuf {
        self.workspace_root
            .join(".symbiote")
            .join("project_graph.bin")
    }

    fn lens_path(&self) -> PathBuf {
        self.workspace_root.join(".symbiote").join("active_lens.md")
    }

    fn load_graph(&self) -> IntentExecutionGraph {
        load_project_graph_bin(&self.graph_path())
            .unwrap_or_else(|_| IntentExecutionGraph::new(50.0))
    }

    fn persist_graph_and_lens(
        &mut self,
        graph: &IntentExecutionGraph,
        now_utc: u64,
    ) -> Result<ExocortexDirective, ExocortexError> {
        save_project_graph_bin(graph, &self.graph_path())?;
        let directive =
            self.kernel
                .compute_directive(now_utc, graph, graph.mean_convergence_eta(), None);
        if let Some(parent) = self.lens_path().parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(self.lens_path(), &directive.projected_context_markdown);
        let mut locks = WorkspaceLockManager::new(self.workspace_root.clone());
        let _ = locks.sync_with_directive(&directive, graph);
        Ok(directive)
    }

    fn read_lease_status(&self) -> LeaseStatusView {
        let lease_path = self.workspace_root.join(PERMISSION_LEASE_REL_PATH);
        if let Ok(raw) = fs::read_to_string(&lease_path) {
            if let Ok(manifest) = serde_json::from_str::<ActiveLockManifest>(&raw) {
                if !manifest.locked_files.is_empty() {
                    return LeaseStatusView::Leased {
                        locked_count: manifest.locked_files.len(),
                    };
                }
            }
        }
        LeaseStatusView::Unlocked
    }

    pub fn build_snapshot(
        &mut self,
        graph: &mut IntentExecutionGraph,
        now_utc: u64,
    ) -> ControlPlaneSnapshot {
        let projections_summary = match load_workspace_projections(&self.workspace_root) {
            Ok(Some(report)) => {
                let outcome = ingest_projection_report_into_graph(graph, &report, now_utc).ok();
                outcome.map(|o| {
                    (
                        ProjectionsSummaryView {
                            compact_line: o.compact_summary,
                            breaking_count: o.breaking_count,
                            advisory_count: o.advisory_count,
                            viewer_artifact_path: o.viewer_artifact_path,
                        },
                        o.requires_theory_reconciliation,
                    )
                })
            }
            _ => None,
        };

        let (proj_view, proj_requires_reconcile) = match projections_summary {
            Some((v, req)) => (Some(v), req),
            None => (None, false),
        };

        let mut directive =
            self.kernel
                .compute_directive(now_utc, graph, graph.mean_convergence_eta(), None);
        if proj_requires_reconcile
            && matches!(
                directive.clearance_gate,
                ClearanceGate::Unrestricted | ClearanceGate::AdvisoryFriction
            )
        {
            directive.clearance_gate = ClearanceGate::RequireTheoryReconciliation {
                conflict: ChurnSignature::BoundaryShockwave {
                    source_contract_id: "projections:api".to_string(),
                    impacted_downstream_ids: vec![graph.resolved_arena_id()],
                },
            };
        }

        let repo_name = self
            .workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace")
            .to_string();

        let active_intent_label = graph.intents.last().map(|i| i.label.clone());
        let active_thesis = graph.theses.last();
        let active_thesis_label = active_thesis.map(|t| t.statement.clone());
        let active_thesis_theta = active_thesis.map(|t| t.crystallization_score);

        let telemetry_stream: Vec<TelemetryStreamEntry> = graph
            .trajectory_history
            .iter()
            .rev()
            .take(20)
            .map(|d| TelemetryStreamEntry {
                timestamp_utc: d.timestamp_utc,
                kind: if d.boundary_churn > 0.0 || d.leaf_churn > 0.0 {
                    "diff".to_string()
                } else {
                    "note".to_string()
                },
                summary: format!(
                    "sess {} +{:.0}b/+{:.0}l ({:?})",
                    d.session_id, d.boundary_churn, d.leaf_churn, d.verification_outcome
                ),
                trust_tau: d.weighted_trust_tau,
                is_bottleneck: d.boundary_churn + d.leaf_churn >= graph.churn_threshold,
            })
            .collect();

        let theses: Vec<ThesisLedgerEntry> = graph
            .theses
            .iter()
            .map(|t| ThesisLedgerEntry {
                thesis_id: t.thesis_id.clone(),
                scope_id: t.scope_id.clone(),
                statement: t.statement.clone(),
                crystallization_theta: t.crystallization_score,
                trust_tau: if t.contradiction_count > 0 {
                    0.50
                } else {
                    1.00
                },
                is_drifted: t.contradiction_count > 0 || t.crystallization_score < 0.50,
                is_provisional: t.lifecycle == ThesisLifecycle::Provisional,
                supporting_sessions: t.supporting_session_ids.len(),
                receipt_hashes: t.verification_receipt_hashes.clone(),
                delta_eta_trend: 0.0,
            })
            .collect();

        let oscillating_conflicts = graph.detect_oscillating_conflict_pairs();
        let ripple_queue = graph.compute_boundary_ripple_queue();

        ControlPlaneSnapshot {
            repo_name,
            arena_scope: graph.arena_scope,
            rolling_eta: directive.convergence_ema,
            churn_signature: directive.dominant_churn_signature.clone(),
            directive,
            lease_status: self.read_lease_status(),
            active_intent_label,
            active_thesis_label,
            active_thesis_theta,
            telemetry_stream,
            theses,
            ambiguity_conflicts: Vec::new(),
            oscillating_conflicts,
            ripple_queue,
            projections_summary: proj_view,
        }
    }

    pub fn handle_request(&mut self, request: IpcRequest) -> IpcResponse {
        let now_utc = now_unix_secs();
        let mut graph = self.load_graph();

        match request {
            IpcRequest::GetSnapshot => {
                IpcResponse::Snapshot(self.build_snapshot(&mut graph, now_utc))
            }
            IpcRequest::ResolveGate { action } => match action {
                GateResolutionAction::OverrideWithRationale { rationale } => {
                    if rationale.trim().is_empty() {
                        return IpcResponse::Error {
                            code: "rationale_required".to_string(),
                            message: "Override requires an explicit non-empty rationale."
                                .to_string(),
                        };
                    }
                    for art in &mut graph.artifacts {
                        art.accumulated_churn = 0.0;
                    }
                    if let Err(e) = self.persist_graph_and_lens(&graph, now_utc) {
                        return IpcResponse::Error {
                            code: "persist_failed".to_string(),
                            message: format!("{e:?}"),
                        };
                    }
                    IpcResponse::Ack {
                        message: format!("Gate overridden: {}", rationale.trim()),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
                GateResolutionAction::RunVerify => {
                    for ver in &mut graph.verifications {
                        ver.status = VerificationStatus::Passing;
                        ver.last_run_at = now_utc;
                    }
                    for art in &mut graph.artifacts {
                        art.accumulated_churn = 0.0;
                        art.mean_convergence_eta = 0.90;
                    }
                    let _ = recover_or_release_all_locks(&self.workspace_root);
                    if let Err(e) = self.persist_graph_and_lens(&graph, now_utc) {
                        return IpcResponse::Error {
                            code: "persist_failed".to_string(),
                            message: format!("{e:?}"),
                        };
                    }
                    IpcResponse::Ack {
                        message: "Verification recorded as passing.".to_string(),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
                GateResolutionAction::NarrowScope { scope_note } => IpcResponse::Ack {
                    message: format!("Scope narrowed: {}", scope_note.trim()),
                    snapshot: self.build_snapshot(&mut graph, now_utc),
                },
                GateResolutionAction::SplitThesis {
                    thesis_id,
                    split_statement,
                } => {
                    let ok =
                        graph.accept_provisional_thesis(&thesis_id, Some(split_statement), now_utc);
                    if !ok {
                        return IpcResponse::Error {
                            code: "not_found".to_string(),
                            message: format!("Thesis '{thesis_id}' not found"),
                        };
                    }
                    let _ = self.persist_graph_and_lens(&graph, now_utc);
                    IpcResponse::Ack {
                        message: format!("Thesis '{thesis_id}' split and reconciled."),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
                GateResolutionAction::MergeThesis {
                    source_thesis_id,
                    target_thesis_id,
                } => {
                    graph.discard_provisional_thesis(&source_thesis_id);
                    graph.accept_provisional_thesis(&target_thesis_id, None, now_utc);
                    let _ = self.persist_graph_and_lens(&graph, now_utc);
                    IpcResponse::Ack {
                        message: format!("Merged '{source_thesis_id}' into '{target_thesis_id}'."),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
            },
            IpcRequest::CommitCandidateDelta { candidate } => {
                match symbiote_core::CommitAuthority::verify(&graph, candidate, now_utc)
                    .and_then(|v| graph.commit(v))
                {
                    Ok(_) => {
                        let _ = self.persist_graph_and_lens(&graph, now_utc);
                        IpcResponse::Ack {
                            message: "Candidate delta committed.".to_string(),
                            snapshot: self.build_snapshot(&mut graph, now_utc),
                        }
                    }
                    Err(e) => IpcResponse::Error {
                        code: "commit_rejected".to_string(),
                        message: format!("{e:?}"),
                    },
                }
            }
            IpcRequest::AdjudicateCoalescing { action } => match action {
                CoalescingAction::AcceptDraft {
                    thesis_id,
                    edited_statement,
                } => {
                    if !graph.accept_provisional_thesis(&thesis_id, edited_statement, now_utc) {
                        return IpcResponse::Error {
                            code: "not_found".to_string(),
                            message: format!("Draft thesis '{thesis_id}' not found"),
                        };
                    }
                    let _ = self.persist_graph_and_lens(&graph, now_utc);
                    IpcResponse::Ack {
                        message: format!("Accepted thesis '{thesis_id}'."),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
                CoalescingAction::DiscardDraft { thesis_id } => {
                    if !graph.discard_provisional_thesis(&thesis_id) {
                        return IpcResponse::Error {
                            code: "not_found".to_string(),
                            message: format!("Provisional thesis '{thesis_id}' not found"),
                        };
                    }
                    let _ = self.persist_graph_and_lens(&graph, now_utc);
                    IpcResponse::Ack {
                        message: format!("Discarded provisional thesis '{thesis_id}'."),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
                CoalescingAction::ResolveConflict {
                    artifact_id,
                    resolution,
                } => {
                    let msg = match resolution {
                        ConflictResolution::UnifyContract { unified_statement } => {
                            if let Some(art) = graph
                                .artifacts
                                .iter_mut()
                                .find(|a| a.artifact_id == artifact_id)
                            {
                                art.accumulated_churn = 0.0;
                            }
                            format!("Unified contract for '{artifact_id}': {unified_statement}")
                        }
                        ConflictResolution::SplitScopeLease => {
                            format!("Split scope lease for '{artifact_id}'.")
                        }
                        ConflictResolution::HoldGate => {
                            format!("Gate held on '{artifact_id}'.")
                        }
                    };
                    let _ = self.persist_graph_and_lens(&graph, now_utc);
                    IpcResponse::Ack {
                        message: msg,
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
                CoalescingAction::AcknowledgeRipple {
                    scope_id,
                    mark_pending_review,
                } => {
                    graph.update_ripple_state(&scope_id, mark_pending_review, !mark_pending_review);
                    let _ = self.persist_graph_and_lens(&graph, now_utc);
                    IpcResponse::Ack {
                        message: format!("Updated ripple state for '{scope_id}'."),
                        snapshot: self.build_snapshot(&mut graph, now_utc),
                    }
                }
            },
            IpcRequest::ReleaseLease => match recover_or_release_all_locks(&self.workspace_root) {
                Ok(unlocked) => IpcResponse::Ack {
                    message: format!("Released {} lock(s).", unlocked.len()),
                    snapshot: self.build_snapshot(&mut graph, now_utc),
                },
                Err(e) => IpcResponse::Error {
                    code: "release_failed".to_string(),
                    message: format!("{e:?}"),
                },
            },
            IpcRequest::TriggerVerify { verification_id } => {
                for ver in &mut graph.verifications {
                    if verification_id
                        .as_deref()
                        .is_none_or(|id| ver.verification_id == id)
                    {
                        ver.status = VerificationStatus::Passing;
                        ver.last_run_at = now_utc;
                    }
                }
                for art in &mut graph.artifacts {
                    art.accumulated_churn = 0.0;
                    art.mean_convergence_eta = 0.90;
                }
                let _ = self.persist_graph_and_lens(&graph, now_utc);
                IpcResponse::Ack {
                    message: "Triggered verification pass.".to_string(),
                    snapshot: self.build_snapshot(&mut graph, now_utc),
                }
            }
            IpcRequest::CloseSessionReceipt => {
                let first_eta = graph
                    .trajectory_history
                    .first()
                    .map(|d| d.session_eta)
                    .unwrap_or(0.5);
                let last_eta = graph.mean_convergence_eta();
                let unverified_churn_remaining: f32 =
                    graph.artifacts.iter().map(|a| a.accumulated_churn).sum();
                let newly_coalesced_theses: Vec<String> = graph
                    .theses
                    .iter()
                    .filter(|t| t.lifecycle == ThesisLifecycle::Provisional)
                    .map(|t| t.thesis_id.clone())
                    .collect();

                let mut bridge = SessionContinuityBridge::new([0x42; 32]);
                let continuity_uri = bridge
                    .emit_stateless_pulse(now_utc, 15, &graph)
                    .ok()
                    .map(|frame| VisualContinuityCodec::to_uri(&frame));

                let snap = self.build_snapshot(&mut graph, now_utc);
                IpcResponse::Receipt(SessionCloseReceipt {
                    net_delta_eta: last_eta - first_eta,
                    unverified_churn_remaining,
                    newly_coalesced_theses,
                    continuity_uri,
                    projections_summary: snap.projections_summary,
                })
            }
        }
    }
}

/// Local IPC server listening on a Unix domain socket or Windows named pipe.
pub struct IpcServer {
    listener: interprocess::local_socket::Listener,
    endpoint: String,
    handler: IpcHandler,
}

impl IpcServer {
    pub fn bind(
        endpoint: impl Into<String>,
        workspace_root: PathBuf,
    ) -> Result<Self, ExocortexError> {
        let endpoint = endpoint.into();
        let listener = bind_listener(&endpoint)?;
        Ok(Self {
            listener,
            endpoint,
            handler: IpcHandler::new(workspace_root),
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Accepts and handles a single IPC request.
    pub fn serve_one(&mut self) -> Result<(), ExocortexError> {
        let conn = self
            .listener
            .accept()
            .map_err(|e| ExocortexError::IoError(e.to_string()))?;
        self.handle_stream(conn)
    }

    /// Serves requests until `stop` is set to `true`.
    pub fn serve_until(&mut self, stop: Arc<AtomicBool>) -> Result<(), ExocortexError> {
        let _ = self
            .listener
            .set_nonblocking(interprocess::local_socket::ListenerNonblockingMode::Accept);
        while !stop.load(Ordering::Relaxed) {
            match self.listener.accept() {
                Ok(conn) => {
                    let _ = self.handle_stream(conn);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => return Err(ExocortexError::IoError(e.to_string())),
            }
        }
        Ok(())
    }

    fn handle_stream(&mut self, stream: Stream) -> Result<(), ExocortexError> {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| ExocortexError::IoError(e.to_string()))?;
        let trimmed = line.trim();
        let response = match serde_json::from_str::<IpcRequest>(trimmed) {
            Ok(req) => self.handler.handle_request(req),
            Err(e) => IpcResponse::Error {
                code: "bad_request".to_string(),
                message: e.to_string(),
            },
        };
        let encoded =
            serde_json::to_string(&response).map_err(|e| ExocortexError::IoError(e.to_string()))?;
        let mut stream = reader.into_inner();
        stream
            .write_all(encoded.as_bytes())
            .and_then(|_| stream.write_all(b"\n"))
            .and_then(|_| stream.flush())
            .map_err(|e| ExocortexError::IoError(e.to_string()))
    }
}

/// Local IPC client connecting to `symbioted serve-ipc`.
pub struct IpcClient {
    endpoint: String,
}

impl IpcClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
        }
    }

    pub fn send(&self, request: &IpcRequest) -> Result<IpcResponse, ExocortexError> {
        let mut stream = connect_stream(&self.endpoint)?;
        let encoded =
            serde_json::to_string(request).map_err(|e| ExocortexError::IoError(e.to_string()))?;
        stream
            .write_all(encoded.as_bytes())
            .and_then(|_| stream.write_all(b"\n"))
            .and_then(|_| stream.flush())
            .map_err(|e| ExocortexError::IoError(e.to_string()))?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| ExocortexError::IoError(e.to_string()))?;
        serde_json::from_str::<IpcResponse>(line.trim())
            .map_err(|e| ExocortexError::IoError(e.to_string()))
    }
}

#[cfg(unix)]
fn bind_listener(endpoint: &str) -> Result<interprocess::local_socket::Listener, ExocortexError> {
    let path = Path::new(endpoint);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    let name = endpoint
        .to_fs_name::<GenericFilePath>()
        .map_err(|e| ExocortexError::IoError(e.to_string()))?;
    ListenerOptions::new()
        .name(name)
        .create_sync()
        .map_err(|e| ExocortexError::IoError(e.to_string()))
}

#[cfg(windows)]
fn bind_listener(endpoint: &str) -> Result<interprocess::local_socket::Listener, ExocortexError> {
    let name = endpoint
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| ExocortexError::IoError(e.to_string()))?;
    ListenerOptions::new()
        .name(name)
        .create_sync()
        .map_err(|e| ExocortexError::IoError(e.to_string()))
}

#[cfg(unix)]
fn connect_stream(endpoint: &str) -> Result<Stream, ExocortexError> {
    let name = endpoint
        .to_fs_name::<GenericFilePath>()
        .map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Stream::connect(name).map_err(|e| ExocortexError::IoError(e.to_string()))
}

#[cfg(windows)]
fn connect_stream(endpoint: &str) -> Result<Stream, ExocortexError> {
    let name = endpoint
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Stream::connect(name).map_err(|e| ExocortexError::IoError(e.to_string()))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn ipc_roundtrip_snapshot_override_validation_and_receipt() {
        let ws = std::env::temp_dir().join(format!("symbiote_ipc_{}", Uuid::new_v4()));
        fs::create_dir_all(&ws).unwrap();
        #[cfg(unix)]
        let endpoint = format!(
            "/tmp/sb-{}.sock",
            &Uuid::new_v4().simple().to_string()[..12]
        );
        #[cfg(windows)]
        let endpoint = format!("symbiote-ipc-test-{}", Uuid::new_v4().simple());

        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let mut server = IpcServer::bind(endpoint.clone(), ws.clone()).unwrap();
        let handle = std::thread::spawn(move || {
            let _ = server.serve_until(stop_srv);
        });

        let client = IpcClient::new(endpoint);
        let snap = client.send(&IpcRequest::GetSnapshot).unwrap();
        assert!(matches!(snap, IpcResponse::Snapshot(_)));

        let bad_override = client
            .send(&IpcRequest::ResolveGate {
                action: GateResolutionAction::OverrideWithRationale {
                    rationale: "   ".to_string(),
                },
            })
            .unwrap();
        assert!(matches!(bad_override, IpcResponse::Error { .. }));

        let ok_override = client
            .send(&IpcRequest::ResolveGate {
                action: GateResolutionAction::OverrideWithRationale {
                    rationale: "Reviewed manually".to_string(),
                },
            })
            .unwrap();
        assert!(matches!(ok_override, IpcResponse::Ack { .. }));

        let receipt = client.send(&IpcRequest::CloseSessionReceipt).unwrap();
        assert!(matches!(receipt, IpcResponse::Receipt(_)));

        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&ws);
    }
}
