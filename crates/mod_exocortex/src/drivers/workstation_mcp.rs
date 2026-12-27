//! `WorkstationArenaDriver`: MCP server resources/tools and atomic ephemeral
//! `.symbiote/active_lens.md` projection for coding agents and IDEs.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use symbiote_core::{
    ArtifactNode, ArtifactRole, BoundaryEventKind, CanonicalActivityCategory, ChurnSignature,
    DomainId, EnvelopePayload, GraphDelta, IngestEnvelope, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, InvariantStatus, ProjectScopeNode, ProofKind,
    SessionTrajectoryDelta, SourceTrustTier, ThesisNode, VerificationNode, VerificationStatus,
};
use uuid::Uuid;

use super::{DriverInspectionSummary, ExocortexDriver, ExocortexError, RealizeReceipt};
use crate::federation::{save_project_graph_bin, FederatedAlignmentReport};
use crate::fs_locks::{ensure_writable_for_replace, WorkspaceLockManager};
use crate::kernel::{
    evaluate_proposal_with_graph, ActionKind, ActionVerdict, ActorActionProposal,
    ExocortexDirective,
};

pub const RESOURCE_ACTIVE_LENS: &str = "symbiote://context/active_lens";
pub const RESOURCE_GRAPH_BOTTLENECK: &str = "symbiote://graph/bottleneck";
pub const RESOURCE_COMPONENT_THEORIES: &str = "symbiote://graph/theories";
pub const RESOURCE_FEDERATED_ALIGNMENT: &str = "symbiote://graph/federation";

/// Transport-agnostic Model Context Protocol (MCP) request subset.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum McpRequest {
    ReadResource {
        uri: String,
    },
    CallTool {
        name: String,
        arguments: serde_json::Value,
    },
}

/// Transport-agnostic MCP response.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum McpResponse {
    ResourceContent {
        uri: String,
        mime_type: String,
        text: String,
    },
    ToolResult {
        is_error: bool,
        content: serde_json::Value,
    },
    NotFound {
        message: String,
    },
}

/// Exclusive multi-agent lease preventing concurrent mutations on the same `ArtifactNode`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ArtifactLease {
    pub artifact_id: String,
    pub holder_actor_id: String,
    pub acquired_at_utc: u64,
    pub ttl_seconds: u64,
}

impl ArtifactLease {
    pub fn is_active_at(&self, now_utc: u64) -> bool {
        now_utc >= self.acquired_at_utc
            && now_utc <= self.acquired_at_utc.saturating_add(self.ttl_seconds)
    }
}

/// Layer 6B Arena Driver bridging Graph $C$ to coding agents (`pi` CLI) and multi-agent Electron IDEs.
pub struct WorkstationArenaDriver {
    lens_path: Option<PathBuf>,
    project_graph_path: Option<PathBuf>,
    workspace_locks: Option<WorkspaceLockManager>,
    artifact_leases: BTreeMap<String, ArtifactLease>,
    virtual_lens_buffer: String,
    virtual_bottleneck_json: String,
    federated_report: Option<FederatedAlignmentReport>,
    queued_envelopes: Vec<IngestEnvelope>,
    pending_session_deltas: Vec<SessionTrajectoryDelta>,
    last_verdict_summary: String,
}

impl WorkstationArenaDriver {
    /// Creates an in-memory driver (ideal for tests and headless simulation).
    pub fn in_memory() -> Self {
        Self {
            lens_path: None,
            project_graph_path: None,
            workspace_locks: None,
            artifact_leases: BTreeMap::new(),
            virtual_lens_buffer: String::new(),
            virtual_bottleneck_json: "null".to_string(),
            federated_report: None,
            queued_envelopes: Vec::new(),
            pending_session_deltas: Vec::new(),
            last_verdict_summary: "Initialized (in-memory)".to_string(),
        }
    }

    /// Creates a driver projecting ephemeral context atomically to `lens_path`
    /// (e.g., `<workspace>/.symbiote/active_lens.md`).
    pub fn with_lens_path(lens_path: PathBuf) -> Self {
        Self {
            lens_path: Some(lens_path),
            ..Self::in_memory()
        }
    }

    /// Creates a driver that persists the local project graph atomically to `project_graph_path`
    /// (e.g., `<workspace>/.symbiote/project_graph.bin`) and optionally projects `lens_path`.
    pub fn with_project_graph_path(
        lens_path: Option<PathBuf>,
        project_graph_path: PathBuf,
    ) -> Self {
        Self {
            lens_path,
            project_graph_path: Some(project_graph_path),
            ..Self::in_memory()
        }
    }

    /// Creates a full workspace-bound driver managing `.symbiote/active_lens.md`,
    /// `.symbiote/project_graph.bin`, and cross-platform read-only implementation locks.
    pub fn with_workspace_root(workspace_root: PathBuf) -> Self {
        let symbiote_dir = workspace_root.join(".symbiote");
        Self {
            lens_path: Some(symbiote_dir.join("active_lens.md")),
            project_graph_path: Some(symbiote_dir.join("project_graph.bin")),
            workspace_locks: Some(WorkspaceLockManager::new(workspace_root)),
            ..Self::in_memory()
        }
    }

    /// Acquires an exclusive mutation lease on `artifact_id` for `actor_id` until `now_utc + ttl_seconds`.
    pub fn acquire_artifact_lease(
        &mut self,
        artifact_id: impl Into<String>,
        actor_id: impl Into<String>,
        now_utc: u64,
        ttl_seconds: u64,
    ) -> Result<ArtifactLease, String> {
        let artifact_id = artifact_id.into();
        let actor_id = actor_id.into();
        if let Some(existing) = self.artifact_leases.get(&artifact_id) {
            if existing.is_active_at(now_utc) && existing.holder_actor_id != actor_id {
                return Err(format!(
                    "Artifact '{}' is actively leased by '{}' until {}",
                    artifact_id,
                    existing.holder_actor_id,
                    existing
                        .acquired_at_utc
                        .saturating_add(existing.ttl_seconds)
                ));
            }
        }
        let lease = ArtifactLease {
            artifact_id: artifact_id.clone(),
            holder_actor_id: actor_id,
            acquired_at_utc: now_utc,
            ttl_seconds,
        };
        self.artifact_leases.insert(artifact_id, lease.clone());
        Ok(lease)
    }

    /// Releases an active mutation lease held by `actor_id` on `artifact_id`.
    pub fn release_artifact_lease(&mut self, artifact_id: &str, actor_id: &str) -> bool {
        if let Some(existing) = self.artifact_leases.get(artifact_id) {
            if existing.holder_actor_id == actor_id {
                self.artifact_leases.remove(artifact_id);
                return true;
            }
        }
        false
    }

    /// Returns the currently active lease for `artifact_id` at `now_utc`, if any.
    pub fn active_artifact_lease(&self, artifact_id: &str, now_utc: u64) -> Option<&ArtifactLease> {
        self.artifact_leases
            .get(artifact_id)
            .filter(|l| l.is_active_at(now_utc))
    }

    /// Lists workspace-relative file paths currently locked read-only by this driver.
    pub fn locked_files(&self) -> Vec<String> {
        self.workspace_locks
            .as_ref()
            .map(WorkspaceLockManager::locked_relative_paths)
            .unwrap_or_default()
    }

    /// Updates the cached [`FederatedAlignmentReport`] surfaced via MCP theory/alignment queries.
    pub fn set_federated_report(&mut self, report: Option<FederatedAlignmentReport>) {
        self.federated_report = report;
    }

    /// Drains any [`SessionTrajectoryDelta`] entries queued while handling read-only MCP calls.
    pub fn drain_session_deltas(&mut self) -> Vec<SessionTrajectoryDelta> {
        std::mem::take(&mut self.pending_session_deltas)
    }

    /// Handles an embedded MCP resource read or tool call synchronously against an immutable graph.
    pub fn handle_mcp_request(
        &mut self,
        req: McpRequest,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> McpResponse {
        self.dispatch_mcp_request(req, directive, GraphAccess::ReadOnly(graph))
    }

    /// Handles an embedded MCP resource read or tool call synchronously, immediately applying
    /// `symbiote_record_session_delta` and `symbiote_reconcile_thesis` mutations into `graph`.
    pub fn handle_mcp_request_mut(
        &mut self,
        req: McpRequest,
        directive: &ExocortexDirective,
        graph: &mut IntentExecutionGraph,
    ) -> McpResponse {
        self.dispatch_mcp_request(req, directive, GraphAccess::Mutable(graph))
    }

    /// Transport-agnostic MCP JSON-RPC 2.0 handler returning `None` for notifications
    /// (such as `notifications/initialized`) and `Some(json)` for requests with an `id`.
    pub fn handle_json_rpc_message(
        &mut self,
        request_json: &str,
        directive: &ExocortexDirective,
        graph: &mut IntentExecutionGraph,
    ) -> Option<String> {
        let parsed: serde_json::Value = match serde_json::from_str(request_json) {
            Ok(v) => v,
            Err(err) => {
                return Some(
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": serde_json::Value::Null,
                        "error": { "code": -32700, "message": format!("Parse error: {err}") }
                    })
                    .to_string(),
                );
            }
        };

        let method = parsed.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let has_id = parsed.get("id").is_some_and(|v| !v.is_null());
        if !has_id && method.starts_with("notifications/") {
            return None;
        }
        if !has_id && method.is_empty() {
            return Some(
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": serde_json::Value::Null,
                    "error": { "code": -32600, "message": "Invalid Request: missing method" }
                })
                .to_string(),
            );
        }

        let id = parsed.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let params = parsed
            .get("params")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));

        let reply = match method {
            "initialize" => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "serverInfo": { "name": "symbiote-mcp", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "tools": {}, "resources": {} }
                }
            })
            .to_string(),
            "tools/list" => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tool_definitions_json()
                }
            })
            .to_string(),
            "resources/list" => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "resources": [
                        { "uri": RESOURCE_ACTIVE_LENS, "name": "Active Lens", "mimeType": "text/markdown" },
                        { "uri": RESOURCE_GRAPH_BOTTLENECK, "name": "Active Bottleneck", "mimeType": "application/json" },
                        { "uri": RESOURCE_COMPONENT_THEORIES, "name": "Component Theories", "mimeType": "application/json" },
                        { "uri": RESOURCE_FEDERATED_ALIGNMENT, "name": "Federated Alignment", "mimeType": "application/json" }
                    ]
                }
            })
            .to_string(),
            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                match self.handle_mcp_request_mut(McpRequest::ReadResource { uri }, directive, graph)
                {
                    McpResponse::ResourceContent {
                        uri,
                        mime_type,
                        text,
                    } => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "contents": [{ "uri": uri, "mimeType": mime_type, "text": text }] }
                    })
                    .to_string(),
                    McpResponse::NotFound { message } => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": message }
                    })
                    .to_string(),
                    other => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": other
                    })
                    .to_string(),
                }
            }
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                match self.handle_mcp_request_mut(
                    McpRequest::CallTool { name, arguments },
                    directive,
                    graph,
                ) {
                    McpResponse::ToolResult { is_error, content } => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": is_error,
                            "structuredContent": content,
                            "content": [{ "type": "text", "text": content.to_string() }]
                        }
                    })
                    .to_string(),
                    McpResponse::NotFound { message } => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": message }
                    })
                    .to_string(),
                    other => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": other
                    })
                    .to_string(),
                }
            }
            _ => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            })
            .to_string(),
        };

        if !has_id {
            return None;
        }
        Some(reply)
    }

    /// Transport-agnostic MCP JSON-RPC 2.0 handler returning a JSON string (or empty string for notifications).
    ///
    /// Supports `initialize`, `tools/list`, `tools/call`, `resources/list`, and `resources/read`.
    pub fn handle_json_rpc(
        &mut self,
        request_json: &str,
        directive: &ExocortexDirective,
        graph: &mut IntentExecutionGraph,
    ) -> String {
        self.handle_json_rpc_message(request_json, directive, graph)
            .unwrap_or_default()
    }

    fn dispatch_mcp_request(
        &mut self,
        req: McpRequest,
        directive: &ExocortexDirective,
        mut graph: GraphAccess<'_>,
    ) -> McpResponse {
        match req {
            McpRequest::ReadResource { uri } => match uri.as_str() {
                RESOURCE_ACTIVE_LENS => McpResponse::ResourceContent {
                    uri,
                    mime_type: "text/markdown".to_string(),
                    text: if self.virtual_lens_buffer.is_empty() {
                        directive.projected_context_markdown.clone()
                    } else {
                        self.virtual_lens_buffer.clone()
                    },
                },
                RESOURCE_GRAPH_BOTTLENECK => McpResponse::ResourceContent {
                    uri,
                    mime_type: "application/json".to_string(),
                    text: self.virtual_bottleneck_json.clone(),
                },
                RESOURCE_COMPONENT_THEORIES => {
                    let text = serde_json::to_string_pretty(&build_component_theory_payload(
                        None,
                        None,
                        None,
                        None,
                        directive,
                        graph.as_ref(),
                        self.federated_report.as_ref(),
                    ))
                    .unwrap_or_else(|_| "{}".to_string());
                    McpResponse::ResourceContent {
                        uri,
                        mime_type: "application/json".to_string(),
                        text,
                    }
                }
                RESOURCE_FEDERATED_ALIGNMENT => {
                    let report = self.federated_report.clone().unwrap_or_default();
                    let text =
                        serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string());
                    McpResponse::ResourceContent {
                        uri,
                        mime_type: "application/json".to_string(),
                        text,
                    }
                }
                _ => McpResponse::NotFound {
                    message: format!("Unknown MCP resource URI: {uri}"),
                },
            },
            McpRequest::CallTool { name, arguments } => match name.as_str() {
                "symbiote_get_active_lens" => {
                    let g = graph.as_ref();
                    let markdown = if self.virtual_lens_buffer.is_empty() {
                        directive.projected_context_markdown.clone()
                    } else {
                        self.virtual_lens_buffer.clone()
                    };
                    McpResponse::ToolResult {
                        is_error: false,
                        content: serde_json::json!({
                            "arena_id": g.resolved_arena_id(),
                            "arena_scope": g.arena_scope.as_str(),
                            "parent_arena_id": g.parent_arena_id,
                            "operating_mode": directive.operating_mode,
                            "clearance_gate": directive.clearance_gate,
                            "pacing": directive.pacing,
                            "convergence_ema": directive.convergence_ema,
                            "mean_crystallization_theta": directive.mean_crystallization_theta,
                            "dominant_churn_signature": directive.dominant_churn_signature,
                            "active_bottleneck": directive.active_bottleneck,
                            "markdown": markdown,
                        }),
                    }
                }
                "symbiote_plan_upsert" => self.handle_plan_upsert(&arguments, graph.as_mut()),
                "symbiote_get_component_theory" => {
                    let module_hint = arguments.get("module").and_then(|v| v.as_str());
                    let scope_id = arguments.get("scope_id").and_then(|v| v.as_str());
                    let artifact_id = arguments.get("artifact_id").and_then(|v| v.as_str());
                    let thesis_id = arguments.get("thesis_id").and_then(|v| v.as_str());
                    let payload = build_component_theory_payload(
                        scope_id,
                        artifact_id,
                        thesis_id,
                        module_hint,
                        directive,
                        graph.as_ref(),
                        self.federated_report.as_ref(),
                    );
                    self.last_verdict_summary = format!(
                        "Queried component theory (theta={:.2}, sig={:?})",
                        directive.mean_crystallization_theta, directive.dominant_churn_signature
                    );
                    McpResponse::ToolResult {
                        is_error: false,
                        content: payload,
                    }
                }
                "symbiote_get_federated_alignment" => {
                    let arena_filter = arguments
                        .get("category_id")
                        .or_else(|| arguments.get("arena_id"))
                        .and_then(|v| v.as_str());
                    let mut report = self.federated_report.clone().unwrap_or_default();
                    if let Some(filter) = arena_filter {
                        report.layer_summaries.retain(|s| s.arena_id == filter);
                        report.drift_warnings.retain(|w| w.category_id == filter);
                        report.project_count = report
                            .layer_summaries
                            .iter()
                            .filter(|s| s.arena_scope == symbiote_core::ArenaScope::Project)
                            .count();
                    }
                    self.last_verdict_summary = format!(
                        "Queried federated alignment (arenas={}, align={:.2}, warnings={})",
                        report.mounted_arena_count,
                        report.trajectory_alignment_score,
                        report.drift_warnings.len()
                    );
                    McpResponse::ToolResult {
                        is_error: false,
                        content: serde_json::to_value(&report).unwrap_or_default(),
                    }
                }
                "symbiote_check_mutation" => {
                    let actor_id = arguments
                        .get("actor_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("mcp_agent")
                        .to_string();
                    let target_artifact_id = arguments
                        .get("artifact_id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let estimated_magnitude = arguments
                        .get("estimated_magnitude")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(10.0) as f32;
                    let action_kind = arguments
                        .get("action_kind")
                        .and_then(|v| v.as_str())
                        .map(parse_action_kind)
                        .unwrap_or(ActionKind::MutateArtifact);

                    let proposal = ActorActionProposal {
                        proposal_id: Uuid::new_v4(),
                        actor_id,
                        action_kind,
                        target_artifact_id,
                        target_verification_id: arguments
                            .get("verification_id")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                        estimated_magnitude,
                    };
                    let verdict = self.on_actor_proposal(&proposal, directive, graph.as_ref());
                    let is_error = matches!(verdict, ActionVerdict::Denied { .. });
                    McpResponse::ToolResult {
                        is_error,
                        content: serde_json::to_value(&verdict).unwrap_or_default(),
                    }
                }
                "symbiote_record_session_delta" => {
                    self.handle_record_session_delta(&arguments, directive, graph.as_mut())
                }
                "symbiote_reconcile_thesis" => {
                    let thesis_id = arguments
                        .get("thesis_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let statement = arguments
                        .get("statement")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let now_utc = arguments
                        .get("now_utc")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(directive.timestamp_utc);
                    if let Some(g) = graph.as_mut() {
                        if g.reconcile_thesis(&thesis_id, &statement, now_utc) {
                            self.virtual_bottleneck_json =
                                serde_json::to_string_pretty(&g.slice_bottleneck())
                                    .unwrap_or_else(|_| "null".to_string());
                            if let Some(ref graph_path) = self.project_graph_path {
                                let _ = save_project_graph_bin(g, graph_path);
                            }
                            self.queued_envelopes.push(IngestEnvelope {
                                envelope_id: Uuid::new_v4(),
                                channel_id: self.driver_id().to_string(),
                                observed_at_utc: now_utc,
                                trust_tier: SourceTrustTier::CorroboratedClaim,
                                payload: EnvelopePayload::PassiveTelemetryEvent {
                                    event_kind: BoundaryEventKind::Commit,
                                    raw_magnitude: 1.0,
                                    category_hint: Some(
                                        CanonicalActivityCategory::StructuralDesign,
                                    ),
                                    metadata_json: serde_json::json!({
                                        "thesis_id": thesis_id,
                                        "statement": statement.trim(),
                                        "reconciled": true,
                                    })
                                    .to_string(),
                                },
                            });
                            self.last_verdict_summary =
                                format!("Reconciled thesis '{thesis_id}' (applied=true)");
                            McpResponse::ToolResult {
                                is_error: false,
                                content: serde_json::json!({
                                    "thesis_id": thesis_id,
                                    "applied_to_graph": true,
                                }),
                            }
                        } else {
                            let reason = if statement.trim().is_empty() {
                                "Thesis statement must not be empty."
                            } else {
                                "ThesisNode not found in Graph C."
                            };
                            self.last_verdict_summary =
                                format!("Rejected thesis reconciliation '{thesis_id}'");
                            McpResponse::ToolResult {
                                is_error: true,
                                content: serde_json::json!({
                                    "thesis_id": thesis_id,
                                    "applied_to_graph": false,
                                    "error": reason,
                                }),
                            }
                        }
                    } else {
                        McpResponse::ToolResult {
                            is_error: true,
                            content: serde_json::json!({
                                "thesis_id": thesis_id,
                                "applied_to_graph": false,
                                "error": "Mutable Graph C access is required to reconcile a thesis.",
                            }),
                        }
                    }
                }
                "symbiote_record_verification" => {
                    let verification_id = arguments
                        .get("verification_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if verification_id.len() < 2 {
                        return McpResponse::ToolResult {
                            is_error: true,
                            content: serde_json::json!({
                                "error": "verification_id must be at least 2 non-whitespace characters",
                            }),
                        };
                    }
                    let passed = arguments
                        .get("passed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let now_utc = arguments
                        .get("now_utc")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(directive.timestamp_utc);

                    let (envelope, passed_sha256) = if passed {
                        let content_sha256 = match resolve_receipt_digest(&arguments) {
                            Ok(Some(digest)) => digest,
                            Ok(None) | Err(_) => {
                                return McpResponse::ToolResult {
                                    is_error: true,
                                    content: serde_json::json!({
                                        "error": "missing or invalid receipt proof: provide non-zero 64-hex content_sha256 or non-empty artifact_bytes_utf8 (hashed server-side with SHA-256)",
                                        "verification_id": verification_id,
                                    }),
                                };
                            }
                        };
                        let mut metadata = BTreeMap::new();
                        metadata.insert("verification_id".to_string(), verification_id.clone());
                        metadata.insert("passed".to_string(), "true".to_string());
                        (
                            IngestEnvelope {
                                envelope_id: Uuid::new_v4(),
                                channel_id: self.driver_id().to_string(),
                                observed_at_utc: now_utc,
                                trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                                payload: EnvelopePayload::VerificationProofAttachment {
                                    target_intent_or_artifact_hint: verification_id.clone(),
                                    proof_kind: ProofKind::AutomatedTestReceipt,
                                    content_sha256,
                                    extracted_metadata: metadata,
                                },
                            },
                            Some(content_sha256),
                        )
                    } else {
                        (
                            IngestEnvelope {
                                envelope_id: Uuid::new_v4(),
                                channel_id: self.driver_id().to_string(),
                                observed_at_utc: now_utc,
                                trust_tier: SourceTrustTier::CorroboratedClaim,
                                payload: EnvelopePayload::PassiveTelemetryEvent {
                                    event_kind: BoundaryEventKind::Abort,
                                    raw_magnitude: 1.0,
                                    category_hint: Some(
                                        CanonicalActivityCategory::RigorousVerification,
                                    ),
                                    metadata_json: serde_json::json!({
                                        "verification_id": verification_id,
                                        "passed": false,
                                    })
                                    .to_string(),
                                },
                            },
                            None,
                        )
                    };
                    self.queued_envelopes.push(envelope);
                    let mut applied_to_graph = false;
                    if let Some(g) = graph.as_mut() {
                        let status = if passed {
                            VerificationStatus::Passing
                        } else {
                            VerificationStatus::Failing
                        };
                        let _ = crate::commit_graph_delta(
                            g,
                            "workstation_mcp:record_verification",
                            now_utc,
                            GraphDelta {
                                verification_status_updates: vec![(
                                    verification_id.clone(),
                                    status,
                                    now_utc,
                                )],
                                ..Default::default()
                            },
                        );
                        if let Some(sha256) = passed_sha256 {
                            let mut cleared_artifacts = Vec::new();
                            for ver in &mut g.verifications {
                                if ver.verification_id == verification_id
                                    || ver.linked_artifact_id == verification_id
                                {
                                    ver.verified_proof_hashes.insert(sha256);
                                    cleared_artifacts.push(ver.linked_artifact_id.clone());
                                }
                            }
                            let mut cleared_intents = Vec::new();
                            for art_id in cleared_artifacts {
                                if let Some(art) =
                                    g.artifacts.iter_mut().find(|a| a.artifact_id == art_id)
                                {
                                    art.verified_proof_hashes.insert(sha256);
                                    art.mean_convergence_eta = art.mean_convergence_eta.max(0.90);
                                    art.last_touched_at = art.last_touched_at.max(now_utc);
                                    cleared_intents.extend(art.linked_intent_ids.iter().cloned());
                                }
                            }
                            for intent_id in cleared_intents {
                                if let Some(intent) =
                                    g.intents.iter_mut().find(|i| i.intent_id == intent_id)
                                {
                                    intent.verified_proof_hashes.insert(sha256);
                                    intent.is_proof_satisfied = true;
                                }
                            }
                        }
                        self.virtual_bottleneck_json =
                            serde_json::to_string_pretty(&g.slice_bottleneck())
                                .unwrap_or_else(|_| "null".to_string());
                        if let Some(ref graph_path) = self.project_graph_path {
                            let _ = save_project_graph_bin(g, graph_path);
                        }
                        applied_to_graph = true;
                    }
                    self.last_verdict_summary =
                        format!("Recorded verification '{verification_id}' (passed={passed})");

                    McpResponse::ToolResult {
                        is_error: false,
                        content: serde_json::json!({
                            "status": if applied_to_graph { "applied_and_queued" } else { "queued_for_mod_01" },
                            "applied_to_graph": applied_to_graph,
                            "verification_id": verification_id,
                            "passed": passed,
                        }),
                    }
                }
                _ => McpResponse::NotFound {
                    message: format!("Unknown MCP tool: {name}"),
                },
            },
        }
    }

    fn handle_record_session_delta(
        &mut self,
        arguments: &serde_json::Value,
        directive: &ExocortexDirective,
        graph_mut: Option<&mut IntentExecutionGraph>,
    ) -> McpResponse {
        let now_utc = arguments
            .get("timestamp_utc")
            .or_else(|| arguments.get("now_utc"))
            .and_then(|v| v.as_u64())
            .unwrap_or(directive.timestamp_utc);
        let session_id = arguments
            .get("session_id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("sess_{now_utc}"));
        let active_intent_id = arguments
            .get("active_intent_id")
            .or_else(|| arguments.get("intent_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("unlinked_intent")
            .to_string();

        let mut touched_artifact_ids: Vec<String> = arguments
            .get("touched_artifact_ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if touched_artifact_ids.is_empty() {
            if let Some(single) = arguments.get("artifact_id").and_then(|v| v.as_str()) {
                touched_artifact_ids.push(single.to_string());
            }
        }

        let boundary_churn = arguments
            .get("boundary_churn")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0) as f32;
        let leaf_churn = arguments
            .get("leaf_churn")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0) as f32;
        let session_eta = arguments
            .get("session_eta")
            .or_else(|| arguments.get("eta"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.5)
            .clamp(0.0, 1.0) as f32;

        let verification_outcome = match arguments
            .get("verification_outcome")
            .and_then(|v| v.as_str())
        {
            Some("Verified") => InvariantStatus::Verified,
            Some("BrokenConstraint") => InvariantStatus::BrokenConstraint,
            Some("UnverifiedChurn") => InvariantStatus::UnverifiedChurn,
            _ => match arguments.get("passed").and_then(|v| v.as_bool()) {
                Some(true) => InvariantStatus::Verified,
                Some(false) => InvariantStatus::BrokenConstraint,
                None => InvariantStatus::UnverifiedChurn,
            },
        };

        let receipt_digest = match resolve_receipt_digest(arguments) {
            Ok(digest) => digest,
            Err(msg) => {
                return McpResponse::ToolResult {
                    is_error: true,
                    content: serde_json::json!({
                        "error": msg,
                        "session_id": session_id,
                    }),
                };
            }
        };
        if verification_outcome == InvariantStatus::Verified && receipt_digest.is_none() {
            return McpResponse::ToolResult {
                is_error: true,
                content: serde_json::json!({
                    "error": "missing receipt proof for Verified session delta: provide non-zero 64-hex content_sha256 or non-empty artifact_bytes_utf8 (hashed server-side with SHA-256)",
                    "session_id": session_id,
                }),
            };
        }

        let delta = SessionTrajectoryDelta {
            session_id: session_id.clone(),
            timestamp_utc: now_utc,
            active_intent_id: active_intent_id.clone(),
            touched_artifact_ids: touched_artifact_ids.clone(),
            boundary_churn,
            leaf_churn,
            verification_outcome,
            session_eta,
            ..Default::default()
        };

        let event_kind = match verification_outcome {
            InvariantStatus::Verified => BoundaryEventKind::Complete,
            InvariantStatus::BrokenConstraint => BoundaryEventKind::Abort,
            InvariantStatus::UnverifiedChurn => BoundaryEventKind::Commit,
        };
        let trust_tier = match (verification_outcome, receipt_digest) {
            (InvariantStatus::Verified, Some(_)) => SourceTrustTier::VerifiedObjectiveProof,
            _ => SourceTrustTier::CorroboratedClaim,
        };
        let raw_magnitude = (boundary_churn + leaf_churn).max(1.0);

        self.queued_envelopes.push(IngestEnvelope {
            envelope_id: Uuid::new_v4(),
            channel_id: self.driver_id().to_string(),
            observed_at_utc: now_utc,
            trust_tier,
            payload: EnvelopePayload::PassiveTelemetryEvent {
                event_kind,
                raw_magnitude,
                category_hint: Some(CanonicalActivityCategory::StructuralDesign),
                metadata_json: serde_json::json!({
                    "session_id": session_id,
                    "active_intent_id": active_intent_id,
                    "file_paths": touched_artifact_ids,
                    "boundary_churn": boundary_churn,
                    "leaf_churn": leaf_churn,
                    "eta": session_eta,
                    "verification_outcome": format!("{verification_outcome:?}"),
                })
                .to_string(),
            },
        });
        let mut envelopes_queued = 1usize;

        if verification_outcome == InvariantStatus::Verified {
            if let Some(content_sha256) = receipt_digest {
                let hint = arguments
                    .get("verification_id")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                    .or_else(|| touched_artifact_ids.first().cloned())
                    .unwrap_or_else(|| session_id.clone());
                let mut metadata = BTreeMap::new();
                metadata.insert("session_id".to_string(), session_id.clone());
                metadata.insert("passed".to_string(), "true".to_string());
                self.queued_envelopes.push(IngestEnvelope {
                    envelope_id: Uuid::new_v4(),
                    channel_id: self.driver_id().to_string(),
                    observed_at_utc: now_utc,
                    trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                    payload: EnvelopePayload::VerificationProofAttachment {
                        target_intent_or_artifact_hint: hint,
                        proof_kind: ProofKind::AutomatedTestReceipt,
                        content_sha256,
                        extracted_metadata: metadata,
                    },
                });
                envelopes_queued += 1;
            }
        }

        let (applied_to_graph, updated_theta, updated_sig) = if let Some(g) = graph_mut {
            g.record_session_delta(delta);
            self.virtual_bottleneck_json = serde_json::to_string_pretty(&g.slice_bottleneck())
                .unwrap_or_else(|_| "null".to_string());
            if let Some(ref graph_path) = self.project_graph_path {
                let _ = save_project_graph_bin(g, graph_path);
            }
            (
                true,
                Some(g.mean_crystallization_theta()),
                Some(g.dominant_churn_signature()),
            )
        } else {
            self.pending_session_deltas.push(delta);
            (false, None, None)
        };

        self.last_verdict_summary = format!(
            "Recorded session '{session_id}' ({verification_outcome:?}, envelopes={envelopes_queued})"
        );

        McpResponse::ToolResult {
            is_error: false,
            content: serde_json::json!({
                "status": if applied_to_graph { "recorded_into_graph_c" } else { "queued_for_graph_c_and_mod_01" },
                "session_id": session_id,
                "applied_to_graph": applied_to_graph,
                "envelopes_queued": envelopes_queued,
                "mean_crystallization_theta": updated_theta,
                "dominant_churn_signature": updated_sig,
            }),
        }
    }

    fn handle_plan_upsert(
        &mut self,
        arguments: &serde_json::Value,
        graph_mut: Option<&mut IntentExecutionGraph>,
    ) -> McpResponse {
        let Some(g) = graph_mut else {
            return McpResponse::ToolResult {
                is_error: true,
                content: serde_json::json!({
                    "error": "Mutable Graph C access is required for symbiote_plan_upsert."
                }),
            };
        };

        let mut delta = GraphDelta::default();

        if let Some(arr) = arguments.get("scopes").and_then(|v| v.as_array()) {
            for item in arr {
                let scope_id = item
                    .get("scope_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if scope_id.is_empty() {
                    continue;
                }
                let deps = item
                    .get("upstream_contract_dependencies")
                    .and_then(|v| v.as_array())
                    .map(|d| {
                        d.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                delta.upserted_scopes.push(ProjectScopeNode {
                    scope_id: scope_id.to_string(),
                    upstream_contract_dependencies: deps,
                });
            }
        }

        if let Some(arr) = arguments.get("theses").and_then(|v| v.as_array()) {
            for item in arr {
                let thesis_id = item
                    .get("thesis_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let statement = item
                    .get("statement")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if thesis_id.is_empty() || statement.is_empty() {
                    continue;
                }
                let scope_id = item
                    .get("scope_id")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| g.resolved_arena_id());
                let linked_intent_ids = string_array_field(item, "linked_intent_ids");
                let linked_artifact_ids = string_array_field(item, "linked_artifact_ids");
                let crystallization_score = item
                    .get("crystallization_score")
                    .and_then(|v| v.as_f64())
                    .map(|v| (v as f32).clamp(0.0, 1.0))
                    .unwrap_or(0.50);
                delta.upserted_theses.push(ThesisNode {
                    thesis_id: thesis_id.to_string(),
                    scope_id,
                    statement: statement.to_string(),
                    linked_intent_ids,
                    linked_artifact_ids,
                    contradiction_count: item
                        .get("contradiction_count")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32,
                    crystallization_score,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                });
            }
        }

        if let Some(arr) = arguments.get("intents").and_then(|v| v.as_array()) {
            for item in arr {
                let intent_id = item
                    .get("intent_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let label = item
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or(intent_id)
                    .trim();
                if intent_id.is_empty() {
                    continue;
                }
                let domain_slot = item
                    .get("domain_slot")
                    .and_then(|v| v.as_str())
                    .and_then(DomainId::from_key)
                    .unwrap_or(DomainId::Architecture);
                let lifecycle_state = match item.get("lifecycle_state").and_then(|v| v.as_str()) {
                    Some("Fulfilled") => IntentLifecycleState::Fulfilled,
                    Some("Pruned") => IntentLifecycleState::Pruned,
                    _ => IntentLifecycleState::StrictContract,
                };
                delta.upserted_intents.push(IntentNode {
                    intent_id: intent_id.to_string(),
                    label: label.to_string(),
                    domain_slot,
                    deadline_window_active: item
                        .get("deadline_window_active")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                    lifecycle_state,
                    ..Default::default()
                });
            }
        }

        if let Some(arr) = arguments.get("artifacts").and_then(|v| v.as_array()) {
            for item in arr {
                let artifact_id = item
                    .get("artifact_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if artifact_id.is_empty() {
                    continue;
                }
                let label = item
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or(artifact_id)
                    .trim();
                let role = match item.get("role").and_then(|v| v.as_str()) {
                    Some("BoundaryContract") | Some("boundary_contract") => {
                        ArtifactRole::BoundaryContract
                    }
                    _ => ArtifactRole::InternalImplementation,
                };
                let scope_id = item
                    .get("scope_id")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                    .or_else(|| Some(g.resolved_arena_id()));
                delta.upserted_artifacts.push(ArtifactNode {
                    artifact_id: artifact_id.to_string(),
                    label: label.to_string(),
                    linked_intent_ids: string_array_field(item, "linked_intent_ids"),
                    role,
                    scope_id,
                    ..Default::default()
                });
            }
        }

        if let Some(arr) = arguments.get("verifications").and_then(|v| v.as_array()) {
            for item in arr {
                let verification_id = item
                    .get("verification_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let linked_artifact_id = item
                    .get("linked_artifact_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if verification_id.is_empty() || linked_artifact_id.is_empty() {
                    continue;
                }
                let label = item
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or(verification_id)
                    .trim();
                let status = match item.get("status").and_then(|v| v.as_str()) {
                    Some("Passing") => VerificationStatus::Passing,
                    Some("Failing") => VerificationStatus::Failing,
                    _ => VerificationStatus::Untested,
                };
                delta.upserted_verifications.push(VerificationNode {
                    verification_id: verification_id.to_string(),
                    label: label.to_string(),
                    linked_artifact_id: linked_artifact_id.to_string(),
                    status,
                    last_run_at: item
                        .get("last_run_at")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    ..Default::default()
                });
            }
        }

        let counts = (
            delta.upserted_scopes.len(),
            delta.upserted_theses.len(),
            delta.upserted_intents.len(),
            delta.upserted_artifacts.len(),
            delta.upserted_verifications.len(),
        );
        let _ = crate::commit_graph_delta(g, "workstation_mcp:plan_upsert", 0, delta);
        let bottleneck = g.slice_bottleneck();
        self.virtual_bottleneck_json =
            serde_json::to_string_pretty(&bottleneck).unwrap_or_else(|_| "null".to_string());
        if let Some(ref graph_path) = self.project_graph_path {
            let _ = save_project_graph_bin(g, graph_path);
        }
        self.last_verdict_summary = format!(
            "Planned upsert (scopes={}, theses={}, intents={}, artifacts={}, verifications={})",
            counts.0, counts.1, counts.2, counts.3, counts.4
        );

        McpResponse::ToolResult {
            is_error: false,
            content: serde_json::json!({
                "applied_to_graph": true,
                "upserted_scopes": counts.0,
                "upserted_theses": counts.1,
                "upserted_intents": counts.2,
                "upserted_artifacts": counts.3,
                "upserted_verifications": counts.4,
                "mean_crystallization_theta": g.mean_crystallization_theta(),
                "mean_convergence_eta": g.mean_convergence_eta(),
                "active_bottleneck": bottleneck,
            }),
        }
    }
}

fn string_array_field(obj: &serde_json::Value, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn tool_definitions_json() -> serde_json::Value {
    serde_json::json!([
        {
            "name": "symbiote_get_active_lens",
            "description": "Read the current ClearanceGate, PacingEnvelope, active BottleneckSlice, recursive arena scope, and rendered active_lens.md projection.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "symbiote_plan_upsert",
            "description": "Declare or update ProjectScopeNodes, ThesisNodes, IntentNodes, ArtifactNodes (BoundaryContract vs InternalImplementation), and VerificationNodes before coding.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scopes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "scope_id": { "type": "string" },
                                "upstream_contract_dependencies": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["scope_id"]
                        }
                    },
                    "theses": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "thesis_id": { "type": "string" },
                                "scope_id": { "type": "string" },
                                "statement": { "type": "string" },
                                "linked_intent_ids": { "type": "array", "items": { "type": "string" } },
                                "linked_artifact_ids": { "type": "array", "items": { "type": "string" } },
                                "crystallization_score": { "type": "number" }
                            },
                            "required": ["thesis_id", "statement"]
                        }
                    },
                    "intents": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "intent_id": { "type": "string" },
                                "label": { "type": "string" },
                                "domain_slot": { "type": "string" },
                                "deadline_window_active": { "type": "boolean" },
                                "lifecycle_state": { "type": "string", "enum": ["StrictContract", "Fulfilled", "Pruned"] }
                            },
                            "required": ["intent_id"]
                        }
                    },
                    "artifacts": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "artifact_id": { "type": "string" },
                                "label": { "type": "string" },
                                "role": { "type": "string", "enum": ["BoundaryContract", "InternalImplementation"] },
                                "scope_id": { "type": "string" },
                                "linked_intent_ids": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["artifact_id"]
                        }
                    },
                    "verifications": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "verification_id": { "type": "string" },
                                "label": { "type": "string" },
                                "linked_artifact_id": { "type": "string" },
                                "status": { "type": "string", "enum": ["Untested", "Passing", "Failing"] }
                            },
                            "required": ["verification_id", "linked_artifact_id"]
                        }
                    }
                }
            }
        },
        {
            "name": "symbiote_get_component_theory",
            "description": "Inspect active ThesisNode invariants, Theta crystallization score, ChurnSignature, and upstream/downstream dependencies.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "module": { "type": "string" },
                    "scope_id": { "type": "string" },
                    "artifact_id": { "type": "string" },
                    "thesis_id": { "type": "string" }
                }
            }
        },
        {
            "name": "symbiote_get_federated_alignment",
            "description": "Inspect recursive Session -> Repository -> Project -> MetaFederation trajectory alignment score, mounted arenas, and drift warnings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "category_id": { "type": "string" },
                    "arena_id": { "type": "string" }
                }
            }
        },
        {
            "name": "symbiote_check_mutation",
            "description": "Pre-execution gate checking ClearanceGate, ChurnSignature conflicts, intent drift, and active BottleneckSlice before editing artifacts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "actor_id": { "type": "string" },
                    "artifact_id": { "type": "string" },
                    "verification_id": { "type": "string" },
                    "action_kind": { "type": "string", "enum": ["ReadContext", "MutateArtifact", "ExecuteVerification", "UpdateThesisContract", "ExternalDispatch", "PhysicalActuation"] },
                    "estimated_magnitude": { "type": "number" }
                }
            }
        },
        {
            "name": "symbiote_record_session_delta",
            "description": "Record a SessionTrajectoryDelta into Graph C and queue corroborated telemetry envelopes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "active_intent_id": { "type": "string" },
                    "touched_artifact_ids": { "type": "array", "items": { "type": "string" } },
                    "artifact_id": { "type": "string" },
                    "boundary_churn": { "type": "number" },
                    "leaf_churn": { "type": "number" },
                    "session_eta": { "type": "number" },
                    "verification_outcome": { "type": "string", "enum": ["Verified", "UnverifiedChurn", "BrokenConstraint"] },
                    "passed": { "type": "boolean" },
                    "verification_id": { "type": "string" },
                    "content_sha256": {
                        "type": "string",
                        "description": "Non-zero 64-hex SHA-256 receipt digest. Required when verification_outcome is Verified unless artifact_bytes_utf8 is provided."
                    },
                    "artifact_bytes_utf8": {
                        "type": "string",
                        "description": "Raw test or command output (UTF-8). When content_sha256 is omitted, Symbiote computes the SHA-256 digest server-side."
                    },
                    "timestamp_utc": { "type": "integer" }
                },
                "required": ["active_intent_id"]
            }
        },
        {
            "name": "symbiote_record_verification",
            "description": "Record an AutomatedTestReceipt or verification failure into Graph C and Mod-01.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "verification_id": { "type": "string" },
                    "passed": { "type": "boolean" },
                    "content_sha256": {
                        "type": "string",
                        "description": "Non-zero 64-hex SHA-256 receipt digest. Required when passed is true unless artifact_bytes_utf8 is provided."
                    },
                    "artifact_bytes_utf8": {
                        "type": "string",
                        "description": "Raw test or command output (UTF-8). When content_sha256 is omitted, Symbiote computes the SHA-256 digest server-side."
                    },
                    "now_utc": { "type": "integer" }
                },
                "required": ["verification_id", "passed"]
            }
        },
        {
            "name": "symbiote_reconcile_thesis",
            "description": "Reconcile a contested ThesisNode contract statement after OscillatingConflict or BoundaryShockwave.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "thesis_id": { "type": "string" },
                    "statement": { "type": "string" },
                    "now_utc": { "type": "integer" }
                },
                "required": ["thesis_id", "statement"]
            }
        }
    ])
}

impl ExocortexDriver for WorkstationArenaDriver {
    fn driver_id(&self) -> &'static str {
        "workstation_mcp"
    }

    fn realize_directive(
        &mut self,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> Result<RealizeReceipt, ExocortexError> {
        self.virtual_lens_buffer = directive.projected_context_markdown.clone();
        self.virtual_bottleneck_json = serde_json::to_string_pretty(&directive.active_bottleneck)
            .unwrap_or_else(|_| "null".to_string());

        if let Some(path) = &self.lens_path {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| ExocortexError::IoError(e.to_string()))?;
            }
            let tmp_path = path.with_extension("md.tmp");
            fs::write(&tmp_path, self.virtual_lens_buffer.as_bytes())
                .map_err(|e| ExocortexError::IoError(e.to_string()))?;
            ensure_writable_for_replace(path)?;
            fs::rename(&tmp_path, path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
        }

        if let Some(graph_path) = &self.project_graph_path {
            save_project_graph_bin(graph, graph_path)?;
        }

        if let Some(locks) = &mut self.workspace_locks {
            locks.sync_with_directive(directive, graph)?;
        }

        Ok(RealizeReceipt {
            driver_id: self.driver_id().to_string(),
            directive_seq: directive.directive_seq,
            summary: format!(
                "Projected active_lens ({} bytes, theta={:.2})",
                self.virtual_lens_buffer.len(),
                directive.mean_crystallization_theta
            ),
        })
    }

    fn on_actor_proposal(
        &mut self,
        proposal: &ActorActionProposal,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> ActionVerdict {
        if proposal.action_kind == ActionKind::MutateArtifact {
            if let Some(art_id) = proposal.target_artifact_id.as_deref() {
                if let Some((holder, expires)) = self
                    .active_artifact_lease(art_id, directive.timestamp_utc)
                    .filter(|lease| lease.holder_actor_id != proposal.actor_id)
                    .map(|lease| {
                        (
                            lease.holder_actor_id.clone(),
                            lease.acquired_at_utc.saturating_add(lease.ttl_seconds),
                        )
                    })
                {
                    let reason = format!(
                        "Artifact '{}' is currently leased by '{}' (expires at {}).",
                        art_id, holder, expires
                    );
                    self.last_verdict_summary = format!("Denied: {reason}");
                    return ActionVerdict::Denied {
                        reason,
                        required_verification: Some("wait_or_release_artifact_lease".to_string()),
                        socratic_challenge: format!(
                            "Concurrent mutation blocked: '{}' holds the active lease on '{}'.",
                            holder, art_id
                        ),
                    };
                }
            }
        }
        let mut verdict = evaluate_proposal_with_graph(proposal, directive, graph);
        if let ActionVerdict::Denied {
            ref mut socratic_challenge,
            ..
        } = verdict
        {
            if let Some(ref target_art) = proposal.target_artifact_id {
                let matched_statements: Vec<&str> = graph
                    .theses
                    .iter()
                    .filter(|t| t.linked_artifact_ids.iter().any(|id| id == target_art))
                    .map(|t| t.statement.as_str())
                    .collect();
                if !matched_statements.is_empty() {
                    socratic_challenge.push_str(&format!(
                        " Linked component invariant(s): [{}].",
                        matched_statements.join("; ")
                    ));
                }
            }
        }
        self.last_verdict_summary = match &verdict {
            ActionVerdict::Allowed { .. } => format!("Allowed {}", proposal.actor_id),
            ActionVerdict::AllowedWithFriction { .. } => {
                format!("AllowedWithFriction {}", proposal.actor_id)
            }
            ActionVerdict::Denied { reason, .. } => format!("Denied: {reason}"),
        };
        verdict
    }

    fn drain_ingest_envelopes(&mut self, _now_utc: u64) -> Vec<IngestEnvelope> {
        std::mem::take(&mut self.queued_envelopes)
    }

    fn inspection_summary(&self) -> DriverInspectionSummary {
        DriverInspectionSummary {
            driver_id: self.driver_id().to_string(),
            status_line: self.last_verdict_summary.clone(),
            pending_envelopes: self.queued_envelopes.len(),
        }
    }
}

fn parse_action_kind(raw: &str) -> ActionKind {
    match raw {
        "ReadContext" | "read_context" => ActionKind::ReadContext,
        "ExecuteVerification" | "execute_verification" => ActionKind::ExecuteVerification,
        "UpdateThesisContract" | "update_thesis_contract" => ActionKind::UpdateThesisContract,
        "ExternalDispatch" | "external_dispatch" => ActionKind::ExternalDispatch,
        "PhysicalActuation" | "physical_actuation" => ActionKind::PhysicalActuation,
        _ => ActionKind::MutateArtifact,
    }
}

enum GraphAccess<'a> {
    ReadOnly(&'a IntentExecutionGraph),
    Mutable(&'a mut IntentExecutionGraph),
}

impl<'a> GraphAccess<'a> {
    fn as_ref(&self) -> &IntentExecutionGraph {
        match self {
            Self::ReadOnly(g) => g,
            Self::Mutable(g) => g,
        }
    }

    fn as_mut(&mut self) -> Option<&mut IntentExecutionGraph> {
        match self {
            Self::ReadOnly(_) => None,
            Self::Mutable(g) => Some(g),
        }
    }
}

fn resolve_artifact_ids<'a>(graph: &'a IntentExecutionGraph, token: &str) -> Vec<&'a str> {
    graph
        .artifacts
        .iter()
        .filter(|a| a.artifact_id == token || a.label == token)
        .map(|a| a.artifact_id.as_str())
        .collect()
}

fn build_component_theory_payload(
    scope_filter: Option<&str>,
    artifact_filter: Option<&str>,
    thesis_filter: Option<&str>,
    module_hint: Option<&str>,
    directive: &ExocortexDirective,
    graph: &IntentExecutionGraph,
    federated_report: Option<&FederatedAlignmentReport>,
) -> serde_json::Value {
    let has_filter = scope_filter.is_some()
        || artifact_filter.is_some()
        || thesis_filter.is_some()
        || module_hint.is_some();

    let resolved_artifact_ids: Vec<&str> = artifact_filter
        .map(|af| resolve_artifact_ids(graph, af))
        .unwrap_or_default();
    let module_artifact_ids: Vec<&str> = module_hint
        .map(|mh| resolve_artifact_ids(graph, mh))
        .unwrap_or_default();

    let matched_theses: Vec<&ThesisNode> = graph
        .theses
        .iter()
        .filter(|t| {
            let explicit_match = scope_filter.is_none_or(|sf| t.scope_id == sf)
                && thesis_filter.is_none_or(|tf| t.thesis_id == tf)
                && artifact_filter.is_none_or(|af| {
                    t.linked_artifact_ids
                        .iter()
                        .any(|id| id == af || resolved_artifact_ids.contains(&id.as_str()))
                });
            let module_match = module_hint.is_none_or(|mh| {
                t.scope_id == mh
                    || t.thesis_id == mh
                    || t.linked_artifact_ids
                        .iter()
                        .any(|id| id == mh || module_artifact_ids.contains(&id.as_str()))
            });
            explicit_match && module_match
        })
        .collect();

    let mean_theta = if matched_theses.is_empty() {
        if has_filter {
            0.0
        } else {
            directive.mean_crystallization_theta
        }
    } else {
        matched_theses
            .iter()
            .map(|t| t.crystallization_score)
            .sum::<f32>()
            / matched_theses.len() as f32
    };

    let mut matched_scope_ids: BTreeSet<String> = BTreeSet::new();
    for sf in scope_filter.into_iter().chain(module_hint) {
        if graph.scopes.iter().any(|s| s.scope_id == sf) {
            matched_scope_ids.insert(sf.to_string());
        }
    }
    for t in &matched_theses {
        if !t.scope_id.is_empty() {
            matched_scope_ids.insert(t.scope_id.clone());
        }
    }
    for aid in resolved_artifact_ids
        .iter()
        .chain(module_artifact_ids.iter())
    {
        if let Some(art) = graph.artifacts.iter().find(|a| a.artifact_id == *aid) {
            if let Some(ref sid) = art.scope_id {
                matched_scope_ids.insert(sid.clone());
            }
        }
    }

    let mut upstream_contract_dependencies: Vec<String> = Vec::new();
    for scope in &graph.scopes {
        if !has_filter || matched_scope_ids.contains(&scope.scope_id) {
            for dep in &scope.upstream_contract_dependencies {
                if !upstream_contract_dependencies.contains(dep) {
                    upstream_contract_dependencies.push(dep.clone());
                }
            }
        }
    }

    let mut target_contract_tokens: BTreeSet<String> = BTreeSet::new();
    if let Some(af) = artifact_filter {
        target_contract_tokens.insert(af.to_string());
    }
    for aid in resolved_artifact_ids
        .iter()
        .chain(module_artifact_ids.iter())
    {
        target_contract_tokens.insert((*aid).to_string());
    }
    if let Some(tf) = thesis_filter {
        target_contract_tokens.insert(tf.to_string());
    }
    if let Some(mh) = module_hint {
        target_contract_tokens.insert(mh.to_string());
    }
    for t in &matched_theses {
        target_contract_tokens.insert(t.thesis_id.clone());
        for aid in &t.linked_artifact_ids {
            target_contract_tokens.insert(aid.clone());
        }
    }
    for sf in scope_filter.into_iter().chain(module_hint) {
        for art in &graph.artifacts {
            if art.scope_id.as_deref() == Some(sf) {
                target_contract_tokens.insert(art.artifact_id.clone());
            }
        }
    }

    let mut downstream_dependents: Vec<String> = Vec::new();
    for scope in &graph.scopes {
        if scope
            .upstream_contract_dependencies
            .iter()
            .any(|dep| target_contract_tokens.contains(dep))
            && !downstream_dependents.contains(&scope.scope_id)
        {
            downstream_dependents.push(scope.scope_id.clone());
        }
    }

    let churn_signature: &ChurnSignature = directive
        .active_bottleneck
        .as_ref()
        .map(|b| &b.churn_signature)
        .unwrap_or(&directive.dominant_churn_signature);

    let trajectory_alignment_score = federated_report
        .map(|r| r.trajectory_alignment_score)
        .unwrap_or(1.0);
    let federated_drift_warnings = federated_report
        .map(|r| r.drift_warnings.as_slice())
        .unwrap_or(&[]);

    serde_json::json!({
        "scope_ids": matched_scope_ids.into_iter().collect::<Vec<_>>(),
        "theses": matched_theses,
        "mean_crystallization_theta": mean_theta,
        "churn_signature": churn_signature,
        "clearance_gate": directive.clearance_gate,
        "upstream_contract_dependencies": upstream_contract_dependencies,
        "downstream_dependents": downstream_dependents,
        "active_bottleneck": directive.active_bottleneck,
        "trajectory_alignment_score": trajectory_alignment_score,
        "federated_drift_warnings": federated_drift_warnings,
    })
}

fn resolve_receipt_digest(arguments: &serde_json::Value) -> Result<Option<[u8; 32]>, &'static str> {
    if let Some(raw_sha) = arguments.get("content_sha256") {
        let Some(hex) = raw_sha.as_str() else {
            return Err("invalid non-zero 64-hex content_sha256 receipt digest");
        };
        return parse_hex_sha256(hex)
            .map(Some)
            .ok_or("invalid non-zero 64-hex content_sha256 receipt digest");
    }
    if let Some(raw_artifact) = arguments.get("artifact_bytes_utf8") {
        let Some(text) = raw_artifact.as_str() else {
            return Err("artifact_bytes_utf8 must be a non-empty string");
        };
        if text.trim().is_empty() {
            return Err("artifact_bytes_utf8 must be a non-empty string");
        }
        return Ok(Some(mod_sensory_ingest::sha256_bytes(text.as_bytes())));
    }
    Ok(None)
}

fn parse_hex_sha256(hex: &str) -> Option<[u8; 32]> {
    let trimmed = hex.trim().strip_prefix("0x").unwrap_or(hex.trim());
    if trimmed.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&trimmed[i * 2..i * 2 + 2], 16).ok()?;
    }
    if out == [0u8; 32] {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::ExocortexKernel;
    use symbiote_core::{
        ArtifactNode, DomainId, IntentLifecycleState, IntentNode, VerificationNode,
        VerificationStatus,
    };

    #[test]
    fn mcp_driver_projects_lens_gates_mutation_and_records_verification() {
        let mut graph = IntentExecutionGraph::new(10.0);
        graph.intents.push(IntentNode {
            intent_id: "i1".to_string(),
            label: "Implement Exocortex".to_string(),
            domain_slot: DomainId::Architecture,
            lifecycle_state: IntentLifecycleState::StrictContract,
            deadline_window_active: true,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "artifact_auth_rs".to_string(),
            label: "artifact_auth_rs".to_string(),
            linked_intent_ids: vec!["i1".to_string()],
            accumulated_churn: 25.0,
            mean_convergence_eta: 0.20,
            last_touched_at: 100,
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

        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(200, &graph, 0.20, None);

        let mut driver = WorkstationArenaDriver::in_memory();
        let receipt = driver.realize_directive(&directive, &graph).unwrap();
        assert_eq!(receipt.directive_seq, 1);

        let lens = driver.handle_mcp_request(
            McpRequest::ReadResource {
                uri: RESOURCE_ACTIVE_LENS.to_string(),
            },
            &directive,
            &graph,
        );
        match lens {
            McpResponse::ResourceContent { text, .. } => {
                assert!(text.contains("verify_cargo_test"));
            }
            other => panic!("unexpected MCP response: {other:?}"),
        }

        let check = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_check_mutation".to_string(),
                arguments: serde_json::json!({
                    "actor_id": "claude_code_mcp",
                    "artifact_id": "artifact_auth_rs",
                    "estimated_magnitude": 12.0
                }),
            },
            &directive,
            &graph,
        );
        assert!(matches!(
            check,
            McpResponse::ToolResult { is_error: true, .. }
        ));

        // Passing verification without content_sha256 or with empty verification_id must be rejected
        let missing_digest = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_record_verification".to_string(),
                arguments: serde_json::json!({
                    "verification_id": "verify_cargo_test",
                    "passed": true,
                    "now_utc": 205
                }),
            },
            &directive,
            &graph,
        );
        assert!(matches!(
            missing_digest,
            McpResponse::ToolResult { is_error: true, .. }
        ));
        let empty_id = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_record_verification".to_string(),
                arguments: serde_json::json!({
                    "verification_id": "",
                    "passed": true,
                    "content_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "now_utc": 205
                }),
            },
            &directive,
            &graph,
        );
        assert!(matches!(
            empty_id,
            McpResponse::ToolResult { is_error: true, .. }
        ));
        assert!(driver.drain_ingest_envelopes(205).is_empty());

        let record = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_record_verification".to_string(),
                arguments: serde_json::json!({
                    "verification_id": "verify_cargo_test",
                    "passed": true,
                    "content_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                    "now_utc": 205
                }),
            },
            &directive,
            &graph,
        );
        assert!(matches!(
            record,
            McpResponse::ToolResult {
                is_error: false,
                ..
            }
        ));
        let envelopes = driver.drain_ingest_envelopes(205);
        assert_eq!(envelopes.len(), 1);
        assert_eq!(
            envelopes[0].trust_tier,
            SourceTrustTier::VerifiedObjectiveProof
        );
        match &envelopes[0].payload {
            EnvelopePayload::VerificationProofAttachment { content_sha256, .. } => {
                assert_ne!(*content_sha256, [0u8; 32]);
            }
            other => panic!("expected VerificationProofAttachment, got {other:?}"),
        }

        // Failed check emits PassiveTelemetryEvent(Abort), never VerificationProofAttachment
        driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_record_verification".to_string(),
                arguments: serde_json::json!({
                    "verification_id": "verify_cargo_test",
                    "passed": false,
                    "now_utc": 206
                }),
            },
            &directive,
            &graph,
        );
        let fail_envelopes = driver.drain_ingest_envelopes(206);
        assert_eq!(fail_envelopes.len(), 1);
        assert!(matches!(
            fail_envelopes[0].payload,
            EnvelopePayload::PassiveTelemetryEvent {
                event_kind: BoundaryEventKind::Abort,
                ..
            }
        ));
    }

    #[test]
    fn mcp_driver_exposes_component_theory_records_session_delta_and_json_rpc() {
        use symbiote_core::{ArtifactRole, ProjectScopeNode, ThesisNode};

        let mut graph = IntentExecutionGraph::new(50.0);
        graph.scopes.push(ProjectScopeNode {
            scope_id: "repo_auth".to_string(),
            upstream_contract_dependencies: vec![],
        });
        graph.scopes.push(ProjectScopeNode {
            scope_id: "repo_gateway".to_string(),
            upstream_contract_dependencies: vec!["art_jwt_contract".to_string()],
        });
        graph.theses.push(ThesisNode {
            thesis_id: "thesis_jwt".to_string(),
            scope_id: "repo_auth".to_string(),
            statement: "JWTs are stateless Ed25519 tokens".to_string(),
            linked_intent_ids: vec!["intent_auth_v2".to_string()],
            linked_artifact_ids: vec!["art_jwt_contract".to_string(), "art_jwt_impl".to_string()],
            contradiction_count: 0,
            crystallization_score: 0.65,
            baseline_scope: Default::default(),
            inherits_from_thesis_id: None,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_jwt_contract".to_string(),
            label: "jwt_contract.rs".to_string(),
            role: ArtifactRole::BoundaryContract,
            scope_id: Some("repo_auth".to_string()),
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_jwt_impl".to_string(),
            label: "jwt_impl.rs".to_string(),
            role: ArtifactRole::InternalImplementation,
            scope_id: Some("repo_auth".to_string()),
            ..Default::default()
        });

        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(1_000, &graph, 0.85, None);
        let mut driver = WorkstationArenaDriver::in_memory();
        driver.realize_directive(&directive, &graph).unwrap();

        let theory_resp = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_get_component_theory".to_string(),
                arguments: serde_json::json!({ "scope_id": "repo_auth" }),
            },
            &directive,
            &graph,
        );
        match theory_resp {
            McpResponse::ToolResult { is_error, content } => {
                assert!(!is_error);
                assert_eq!(content["theses"].as_array().unwrap().len(), 1);
                assert_eq!(
                    content["downstream_dependents"].as_array().unwrap()[0],
                    "repo_gateway"
                );
            }
            other => panic!("unexpected response: {other:?}"),
        }

        // JSON-RPC 2.0 record session delta rejects all-zero/invalid content_sha256
        let bad_sha_rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 41,
            "method": "tools/call",
            "params": {
                "name": "symbiote_record_session_delta",
                "arguments": {
                    "session_id": "pi_sess_bad_sha",
                    "timestamp_utc": 1_009,
                    "active_intent_id": "intent_auth_v2",
                    "touched_artifact_ids": ["art_jwt_impl"],
                    "verification_outcome": "Verified",
                    "content_sha256": "0000000000000000000000000000000000000000000000000000000000000000"
                }
            }
        })
        .to_string();
        let bad_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&bad_sha_rpc, &directive, &mut graph))
                .unwrap();
        assert_eq!(bad_reply["result"]["isError"], true);
        assert!(driver.drain_ingest_envelopes(1_009).is_empty());

        // JSON-RPC 2.0 record session delta with receipt digest mutates Graph C and emits Mod-01 envelopes
        let rpc_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "tools/call",
            "params": {
                "name": "symbiote_record_session_delta",
                "arguments": {
                    "session_id": "pi_sess_1",
                    "timestamp_utc": 1_010,
                    "active_intent_id": "intent_auth_v2",
                    "touched_artifact_ids": ["art_jwt_impl"],
                    "boundary_churn": 0.0,
                    "leaf_churn": 14.0,
                    "verification_outcome": "Verified",
                    "content_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                    "session_eta": 0.92
                }
            }
        })
        .to_string();

        let rpc_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&rpc_req, &directive, &mut graph))
                .unwrap();
        assert_eq!(rpc_reply["id"], 42);
        assert_eq!(rpc_reply["result"]["isError"], false);
        assert_eq!(
            rpc_reply["result"]["structuredContent"]["applied_to_graph"],
            true
        );
        assert!((graph.mean_crystallization_theta() - 0.77).abs() < 1e-5);
        assert_eq!(driver.drain_ingest_envelopes(1_010).len(), 2);

        // Verified session delta without a non-zero 64-hex content_sha256 must be rejected
        let missing_sha_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 43,
            "method": "tools/call",
            "params": {
                "name": "symbiote_record_session_delta",
                "arguments": {
                    "session_id": "pi_sess_forged",
                    "timestamp_utc": 1_015,
                    "active_intent_id": "intent_auth_v2",
                    "touched_artifact_ids": ["art_jwt_impl"],
                    "boundary_churn": 0.0,
                    "leaf_churn": 5.0,
                    "verification_outcome": "Verified",
                    "session_eta": 0.95
                }
            }
        })
        .to_string();
        let forged_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&missing_sha_req, &directive, &mut graph))
                .unwrap();
        assert_eq!(
            forged_reply["result"]["isError"], true,
            "Verified session delta without content_sha256 must fail closed"
        );
        assert!(driver.drain_ingest_envelopes(1_015).is_empty());
    }

    #[test]
    fn mcp_receipt_tools_hash_artifact_bytes_utf8_and_advertise_schema() {
        let mut graph = IntentExecutionGraph::new(50.0);
        let mut driver = WorkstationArenaDriver::in_memory();
        let directive =
            ExocortexKernel::new(Default::default()).compute_directive(1_000, &graph, 0.5, None);

        // Tool schemas must document content_sha256 and advertise artifact_bytes_utf8
        let tools = tool_definitions_json();
        for tool_name in [
            "symbiote_record_verification",
            "symbiote_record_session_delta",
        ] {
            let tool = tools
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool should exist in schema");
            let props = &tool["inputSchema"]["properties"];
            assert!(
                props["content_sha256"]["description"]
                    .as_str()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false),
                "{tool_name} should describe content_sha256"
            );
            assert!(
                props["artifact_bytes_utf8"]["description"]
                    .as_str()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false),
                "{tool_name} should describe artifact_bytes_utf8"
            );
        }

        // Empty/whitespace artifact_bytes_utf8 must be rejected
        let empty_raw = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_record_verification".to_string(),
                arguments: serde_json::json!({
                    "verification_id": "ver_raw_output",
                    "passed": true,
                    "artifact_bytes_utf8": "   \n  ",
                    "now_utc": 1_001
                }),
            },
            &directive,
            &graph,
        );
        assert!(matches!(
            empty_raw,
            McpResponse::ToolResult { is_error: true, .. }
        ));
        assert!(driver.drain_ingest_envelopes(1_001).is_empty());

        // Passing verification with raw command output computes SHA-256 server-side
        let raw_output = "test result: ok. 12 passed; 0 failed;";
        let expected_hash = mod_sensory_ingest::sha256_bytes(raw_output.as_bytes());
        let ok_raw = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_record_verification".to_string(),
                arguments: serde_json::json!({
                    "verification_id": "ver_raw_output",
                    "passed": true,
                    "artifact_bytes_utf8": raw_output,
                    "now_utc": 1_002
                }),
            },
            &directive,
            &graph,
        );
        assert!(matches!(
            ok_raw,
            McpResponse::ToolResult {
                is_error: false,
                ..
            }
        ));
        let ver_envs = driver.drain_ingest_envelopes(1_002);
        assert_eq!(ver_envs.len(), 1);
        match &ver_envs[0].payload {
            EnvelopePayload::VerificationProofAttachment { content_sha256, .. } => {
                assert_eq!(*content_sha256, expected_hash);
            }
            other => panic!("expected VerificationProofAttachment, got {other:?}"),
        }

        // Verified session delta with raw command output also hashes server-side
        let delta_raw_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": {
                "name": "symbiote_record_session_delta",
                "arguments": {
                    "session_id": "sess_raw_receipt",
                    "timestamp_utc": 1_003,
                    "active_intent_id": "intent_raw",
                    "touched_artifact_ids": ["art_raw"],
                    "verification_outcome": "Verified",
                    "artifact_bytes_utf8": raw_output,
                    "session_eta": 0.91
                }
            }
        })
        .to_string();
        let delta_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&delta_raw_req, &directive, &mut graph))
                .unwrap();
        assert_eq!(delta_reply["result"]["isError"], false);
        let delta_envs = driver.drain_ingest_envelopes(1_003);
        assert_eq!(delta_envs.len(), 2);
        assert!(delta_envs.iter().any(|e| matches!(
            &e.payload,
            EnvelopePayload::VerificationProofAttachment { content_sha256, .. }
                if *content_sha256 == expected_hash
        )));
    }

    #[test]
    fn mcp_driver_validates_reconciliation_filters_by_label_and_refreshes_resources() {
        use symbiote_core::{ArtifactRole, ProjectScopeNode, ThesisNode};

        let mut graph = IntentExecutionGraph::new(50.0);
        graph.scopes.push(ProjectScopeNode {
            scope_id: "repo_auth".to_string(),
            upstream_contract_dependencies: vec![],
        });
        graph.scopes.push(ProjectScopeNode {
            scope_id: "repo_gateway".to_string(),
            upstream_contract_dependencies: vec!["art_jwt_contract".to_string()],
        });
        graph.theses.push(ThesisNode {
            thesis_id: "thesis_jwt".to_string(),
            scope_id: "repo_auth".to_string(),
            statement: "JWTs are stateless Ed25519 tokens".to_string(),
            linked_intent_ids: vec!["intent_auth_v2".to_string()],
            linked_artifact_ids: vec!["art_jwt_contract".to_string()],
            contradiction_count: 0,
            crystallization_score: 0.65,
            baseline_scope: Default::default(),
            inherits_from_thesis_id: None,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_jwt_contract".to_string(),
            label: "jwt_contract.rs".to_string(),
            role: ArtifactRole::BoundaryContract,
            scope_id: Some("repo_auth".to_string()),
            ..Default::default()
        });

        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(1_000, &graph, 0.85, None);
        let mut driver = WorkstationArenaDriver::in_memory();
        driver.realize_directive(&directive, &graph).unwrap();

        // Finding 4: Querying by artifact label finds theses & downstream dependents
        let label_res = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_get_component_theory".to_string(),
                arguments: serde_json::json!({ "artifact_id": "jwt_contract.rs" }),
            },
            &directive,
            &graph,
        );
        match label_res {
            McpResponse::ToolResult { is_error, content } => {
                assert!(!is_error);
                assert_eq!(content["theses"].as_array().unwrap().len(), 1);
                assert_eq!(
                    content["downstream_dependents"].as_array().unwrap()[0],
                    "repo_gateway"
                );
            }
            other => panic!("unexpected label response: {other:?}"),
        }

        // Finding 4: Combined filters intersect (AND) and empty matches return theta=0.0
        let narrow_res = driver.handle_mcp_request(
            McpRequest::CallTool {
                name: "symbiote_get_component_theory".to_string(),
                arguments: serde_json::json!({
                    "scope_id": "repo_auth",
                    "artifact_id": "unrelated_artifact"
                }),
            },
            &directive,
            &graph,
        );
        match narrow_res {
            McpResponse::ToolResult { content, .. } => {
                assert!(content["theses"].as_array().unwrap().is_empty());
                assert!(
                    (content["mean_crystallization_theta"].as_f64().unwrap() - 0.0).abs() < 1e-6
                );
            }
            other => panic!("unexpected narrow response: {other:?}"),
        }

        // Finding 2: Blank statement reconciliation fails with isError=true and queues no envelopes
        let empty_rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "symbiote_reconcile_thesis",
                "arguments": {
                    "thesis_id": "thesis_jwt",
                    "statement": "   ",
                    "now_utc": 1_010
                }
            }
        })
        .to_string();
        let empty_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&empty_rpc, &directive, &mut graph))
                .unwrap();
        assert_eq!(empty_reply["result"]["isError"], true);
        assert!(driver.drain_ingest_envelopes(1_010).is_empty());

        // Finding 7: Valid reconciliation updates statement AND immediately refreshes theories resource
        let ok_rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "symbiote_reconcile_thesis",
                "arguments": {
                    "thesis_id": "thesis_jwt",
                    "statement": "JWTs use key-versioned Ed25519 claims",
                    "now_utc": 1_020
                }
            }
        })
        .to_string();
        let ok_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&ok_rpc, &directive, &mut graph)).unwrap();
        assert_eq!(ok_reply["result"]["isError"], false);

        let read_rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "resources/read",
            "params": { "uri": RESOURCE_COMPONENT_THEORIES }
        })
        .to_string();
        let read_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&read_rpc, &directive, &mut graph))
                .unwrap();
        let text = read_reply["result"]["contents"][0]["text"]
            .as_str()
            .unwrap();
        assert!(
            text.contains("key-versioned Ed25519 claims"),
            "expected live refreshed theory resource, got: {text}"
        );

        let bottleneck_rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "resources/read",
            "params": { "uri": RESOURCE_GRAPH_BOTTLENECK }
        })
        .to_string();
        let bottleneck_reply: serde_json::Value =
            serde_json::from_str(&driver.handle_json_rpc(&bottleneck_rpc, &directive, &mut graph))
                .unwrap();
        assert_eq!(bottleneck_reply["result"]["contents"][0]["text"], "null");
    }

    #[test]
    fn mcp_driver_supports_plan_upsert_active_lens_input_schemas_and_silent_notifications() {
        let mut graph = IntentExecutionGraph::new(15.0);
        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(1_700_000_000, &graph, 0.85, None);
        let mut driver = WorkstationArenaDriver::in_memory();

        // notifications/initialized has no id and must produce None
        let notif = r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#;
        assert!(driver
            .handle_json_rpc_message(notif, &directive, &mut graph)
            .is_none());

        // tools/list returns all 8 tools with JSON Schema inputSchema
        let list_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
        let list_val: serde_json::Value = serde_json::from_str(
            &driver
                .handle_json_rpc_message(list_req, &directive, &mut graph)
                .unwrap(),
        )
        .unwrap();
        let tools = list_val["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 8);
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));

        // symbiote_plan_upsert populates Graph C from concise planning JSON
        let plan_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "symbiote_plan_upsert",
                "arguments": {
                    "scopes": [{ "scope_id": "repo_core", "upstream_contract_dependencies": [] }],
                    "theses": [{
                        "thesis_id": "th_auth",
                        "scope_id": "repo_core",
                        "statement": "Auth tokens carry short-lived Ed25519 claims",
                        "linked_intent_ids": ["intent_auth"],
                        "linked_artifact_ids": ["src/auth.rs"]
                    }],
                    "intents": [{ "intent_id": "intent_auth", "label": "Harden Auth" }],
                    "artifacts": [{
                        "artifact_id": "src/auth.rs",
                        "role": "BoundaryContract",
                        "linked_intent_ids": ["intent_auth"]
                    }],
                    "verifications": [{
                        "verification_id": "ver_auth",
                        "label": "cargo test auth",
                        "linked_artifact_id": "src/auth.rs"
                    }]
                }
            }
        })
        .to_string();
        let plan_reply: serde_json::Value = serde_json::from_str(
            &driver
                .handle_json_rpc_message(&plan_req, &directive, &mut graph)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(plan_reply["result"]["isError"], false);
        assert_eq!(graph.scopes.len(), 1);
        assert_eq!(graph.theses.len(), 1);
        assert_eq!(graph.intents.len(), 1);
        assert_eq!(graph.artifacts.len(), 1);
        assert_eq!(graph.verifications.len(), 1);

        // symbiote_get_active_lens returns structured state + markdown
        let updated_dir = kernel.compute_directive(1_700_000_010, &graph, 0.85, None);
        let lens_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "symbiote_get_active_lens", "arguments": {} }
        })
        .to_string();
        let lens_reply: serde_json::Value = serde_json::from_str(
            &driver
                .handle_json_rpc_message(&lens_req, &updated_dir, &mut graph)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(lens_reply["result"]["isError"], false);
        assert!(lens_reply["result"]["structuredContent"]["markdown"]
            .as_str()
            .unwrap()
            .contains("Harden Auth"));
    }

    #[test]
    fn workstation_driver_enforces_multi_agent_artifact_leases_with_virtual_clock() {
        let mut graph = IntentExecutionGraph::new(50.0);
        graph.intents.push(IntentNode {
            intent_id: "i_core".into(),
            label: "Core Engine".into(),
            domain_slot: DomainId::Implementation,
            lifecycle_state: IntentLifecycleState::StrictContract,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_core".into(),
            label: "src/core.rs".into(),
            linked_intent_ids: vec!["i_core".into()],
            ..Default::default()
        });

        let mut kernel = ExocortexKernel::default();
        let mut driver = WorkstationArenaDriver::in_memory();

        assert!(driver
            .acquire_artifact_lease("art_core", "agent_alpha", 1_000, 120)
            .is_ok());
        assert!(driver
            .acquire_artifact_lease("art_core", "agent_beta", 1_050, 120)
            .is_err());

        let d1 = kernel.compute_directive(1_050, &graph, 0.90, None);
        let alpha_prop = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "agent_alpha".into(),
            action_kind: ActionKind::MutateArtifact,
            target_artifact_id: Some("art_core".into()),
            target_verification_id: None,
            estimated_magnitude: 5.0,
        };
        assert!(matches!(
            driver.on_actor_proposal(&alpha_prop, &d1, &graph),
            ActionVerdict::Allowed { .. }
        ));

        let beta_prop = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "agent_beta".into(),
            action_kind: ActionKind::MutateArtifact,
            target_artifact_id: Some("art_core".into()),
            target_verification_id: None,
            estimated_magnitude: 5.0,
        };
        assert!(matches!(
            driver.on_actor_proposal(&beta_prop, &d1, &graph),
            ActionVerdict::Denied { .. }
        ));

        // After virtual TTL expires (1_000 + 120 < 1_121), agent_beta can mutate cleanly
        let d2 = kernel.compute_directive(1_121, &graph, 0.90, None);
        assert!(matches!(
            driver.on_actor_proposal(&beta_prop, &d2, &graph),
            ActionVerdict::Allowed { .. }
        ));
    }

    #[test]
    fn passing_record_verification_updates_eta_pacing_and_proof_hashes() {
        let mut graph = IntentExecutionGraph::with_arena(
            "symbiote_repo",
            symbiote_core::ArenaScope::Repository,
            Some(DomainId::Implementation),
            25.0,
        );
        let mut kernel = ExocortexKernel::default();
        let mut driver = WorkstationArenaDriver::in_memory();
        let directive =
            kernel.compute_directive(1_700_000_000, &graph, graph.mean_convergence_eta(), None);
        assert!((directive.convergence_ema - 1.0).abs() < 1e-4);
        assert!((directive.pacing.velocity_scalar - 1.0).abs() < 1e-4);

        let plan_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "symbiote_plan_upsert",
                "arguments": {
                    "scopes": [{ "scope_id": "plugin_packaging" }],
                    "intents": [{ "intent_id": "intent_hooks_json_fix", "label": "Fix hooks" }],
                    "theses": [{
                        "thesis_id": "thesis_flat_lifecycle_hooks",
                        "statement": "Flat lifecycle hooks",
                        "crystallization_score": 0.85,
                        "scope_id": "plugin_packaging",
                        "linked_artifact_ids": ["art_hooks_json"],
                        "linked_intent_ids": ["intent_hooks_json_fix"]
                    }],
                    "artifacts": [{
                        "artifact_id": "art_hooks_json",
                        "label": "hooks/hooks.json",
                        "role": "BoundaryContract",
                        "scope_id": "plugin_packaging",
                        "linked_intent_ids": ["intent_hooks_json_fix"]
                    }],
                    "verifications": [{
                        "verification_id": "ver_agy_plugin_validate",
                        "label": "Validate plugin",
                        "linked_artifact_id": "art_hooks_json",
                        "status": "Untested"
                    }]
                }
            }
        })
        .to_string();
        let plan_reply: serde_json::Value = serde_json::from_str(
            &driver
                .handle_json_rpc_message(&plan_req, &directive, &mut graph)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(plan_reply["result"]["isError"], false);
        assert!((graph.mean_convergence_eta() - 0.50).abs() < 1e-4);

        let hex_digest = "ab".repeat(32);
        let expected_hash = parse_hex_sha256(&hex_digest).unwrap();
        let rec_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "symbiote_record_verification",
                "arguments": {
                    "verification_id": "ver_agy_plugin_validate",
                    "passed": true,
                    "content_sha256": hex_digest,
                    "now_utc": 1_700_000_050
                }
            }
        })
        .to_string();
        let rec_reply: serde_json::Value = serde_json::from_str(
            &driver
                .handle_json_rpc_message(&rec_req, &directive, &mut graph)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(rec_reply["result"]["isError"], false);

        let art = graph
            .artifacts
            .iter()
            .find(|a| a.artifact_id == "art_hooks_json")
            .unwrap();
        assert!(art.is_proof_satisfied);
        assert!(
            art.verified_proof_hashes.contains(&expected_hash),
            "artifact should record content_sha256 receipt"
        );

        let ver = graph
            .verifications
            .iter()
            .find(|v| v.verification_id == "ver_agy_plugin_validate")
            .unwrap();
        assert!(ver.is_proof_satisfied);
        assert!(
            ver.verified_proof_hashes.contains(&expected_hash),
            "verification should record content_sha256 receipt"
        );

        let intent = graph
            .intents
            .iter()
            .find(|i| i.intent_id == "intent_hooks_json_fix")
            .unwrap();
        assert!(
            intent.is_proof_satisfied,
            "linked intent should be marked proof satisfied"
        );
        assert!(intent.verified_proof_hashes.contains(&expected_hash));

        assert!(
            graph.mean_convergence_eta() >= 0.90,
            "expected mean_convergence_eta >= 0.90 after passing verification, got {}",
            graph.mean_convergence_eta()
        );
        let after_dir =
            kernel.compute_directive(1_700_000_060, &graph, graph.mean_convergence_eta(), None);
        assert!(
            after_dir.pacing.velocity_scalar >= 0.90,
            "expected pacing.velocity_scalar >= 0.90 after passing verification, got {}",
            after_dir.pacing.velocity_scalar
        );
    }
}
