//! Recursive 4-Layer Arena Federation & Portable `.symbiote/project_graph.bin` Persistence.
//!
//! Coordinates recursive `IntentExecutionGraph` consensus across all four layers:
//! `Session (L0) -> Repository (L1) -> Project (L2) -> MetaFederation (L3)`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use symbiote_core::{
    ArenaScope, ArenaTrajectorySummary, BottleneckSlice, ChurnSignature, IntentExecutionGraph,
};

use crate::drivers::ExocortexError;

/// Binary magic + format version header for portable `.symbiote/project_graph.bin` files.
pub const PROJECT_GRAPH_BIN_MAGIC: [u8; 5] = *b"SYMG\x01";

/// Maximum permitted `.symbiote/project_graph.bin` file size (16 MiB).
pub const MAX_PROJECT_GRAPH_BIN_BYTES: usize = 16 * 1024 * 1024;

const PROJECT_GRAPH_BIN_HEADER_LEN: usize = 9; // 5-byte magic + 4-byte big-endian CRC32

/// Encodes an [`IntentExecutionGraph`] into the CRC32-integrity-checked binary format used by
/// `.symbiote/project_graph.bin`.
pub fn encode_project_graph_bin(graph: &IntentExecutionGraph) -> Result<Vec<u8>, ExocortexError> {
    let payload =
        serde_json::to_vec(graph).map_err(|err| ExocortexError::IoError(err.to_string()))?;
    let crc = crc32fast::hash(&payload);
    let mut out = Vec::with_capacity(PROJECT_GRAPH_BIN_HEADER_LEN + payload.len());
    out.extend_from_slice(&PROJECT_GRAPH_BIN_MAGIC);
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes and validates magic + CRC32 checksum from `.symbiote/project_graph.bin` bytes.
pub fn decode_project_graph_bin(bytes: &[u8]) -> Result<IntentExecutionGraph, ExocortexError> {
    if bytes.len() < PROJECT_GRAPH_BIN_HEADER_LEN {
        return Err(ExocortexError::IoError(
            "Truncated project_graph.bin header".to_string(),
        ));
    }
    if bytes[0..5] != PROJECT_GRAPH_BIN_MAGIC {
        return Err(ExocortexError::IoError(
            "Invalid project_graph.bin magic or version".to_string(),
        ));
    }
    let expected_crc = u32::from_be_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]);
    let payload = &bytes[PROJECT_GRAPH_BIN_HEADER_LEN..];
    if crc32fast::hash(payload) != expected_crc {
        return Err(ExocortexError::IoError(
            "CRC32 checksum mismatch in project_graph.bin".to_string(),
        ));
    }
    serde_json::from_slice(payload).map_err(|err| ExocortexError::IoError(err.to_string()))
}

/// Atomically writes `graph` to `path` (e.g. `<workspace>/.symbiote/project_graph.bin`).
pub fn save_project_graph_bin(
    graph: &IntentExecutionGraph,
    path: &Path,
) -> Result<(), ExocortexError> {
    let encoded = encode_project_graph_bin(graph)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| ExocortexError::IoError(e.to_string()))?;
        }
    }
    let tmp_path = path.with_extension("bin.tmp");
    fs::write(&tmp_path, &encoded).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    crate::fs_locks::ensure_writable_for_replace(path)?;
    fs::rename(&tmp_path, path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Ok(())
}

/// Reads and verifies an [`IntentExecutionGraph`] from `path` (`.symbiote/project_graph.bin`).
pub fn load_project_graph_bin(path: &Path) -> Result<IntentExecutionGraph, ExocortexError> {
    use std::io::Read;
    let file = fs::File::open(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut bytes = Vec::new();
    file.take((MAX_PROJECT_GRAPH_BIN_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| ExocortexError::IoError(e.to_string()))?;
    if bytes.len() > MAX_PROJECT_GRAPH_BIN_BYTES {
        return Err(ExocortexError::IoError(format!(
            "project_graph.bin exceeds maximum size of {} bytes",
            MAX_PROJECT_GRAPH_BIN_BYTES
        )));
    }
    decode_project_graph_bin(&bytes)
}

/// Root-cause classification for cross-arena or cross-project trajectory drift warnings.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossProjectDriftKind {
    BoundaryShockwave,
    OscillatingConflict,
    CrossDomainStrain,
    BlindDrift,
    LowTrajectoryAlignment,
}

/// Actionable drift warning surfaced across mounted sessions, repositories, projects, or work environments.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CrossProjectDriftWarning {
    pub category_id: String,
    pub drift_kind: CrossProjectDriftKind,
    pub summary: String,
    #[serde(default)]
    pub implicated_projects: Vec<String>,
    pub churn_signature: ChurnSignature,
    #[serde(default)]
    pub bottleneck: Option<BottleneckSlice>,
}

/// Aggregated recursive trajectory alignment snapshot emitted by [`FederatedConsensusEngine`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FederatedAlignmentReport {
    pub mounted_arena_count: usize,
    pub session_count: usize,
    pub repository_count: usize,
    pub project_count: usize,
    pub trajectory_alignment_score: f32,
    pub mean_convergence_eta: f32,
    pub mean_crystallization_theta: f32,
    #[serde(default)]
    pub layer_summaries: Vec<ArenaTrajectorySummary>,
    #[serde(default)]
    pub drift_warnings: Vec<CrossProjectDriftWarning>,
    #[serde(default)]
    pub environment_bottleneck: Option<BottleneckSlice>,
    #[serde(default)]
    pub ripple_queue: Vec<symbiote_core::BoundaryRippleItem>,
}

impl Default for FederatedAlignmentReport {
    fn default() -> Self {
        Self {
            mounted_arena_count: 0,
            session_count: 0,
            repository_count: 0,
            project_count: 0,
            trajectory_alignment_score: 1.0,
            mean_convergence_eta: 1.0,
            mean_crystallization_theta: 0.0,
            layer_summaries: Vec::new(),
            drift_warnings: Vec::new(),
            environment_bottleneck: None,
            ripple_queue: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct MountedArena {
    arena_id: String,
    scope: ArenaScope,
    parent_id: Option<String>,
    graph: IntentExecutionGraph,
    binary_path: Option<PathBuf>,
}

/// Recursive 4-layer consensus orchestrator rolling up `Session (L0) -> Repository (L1) -> Project (L2) -> MetaFederation (L3)`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FederatedConsensusEngine {
    arenas: BTreeMap<String, MountedArena>,
    synthesized_parents: BTreeMap<String, IntentExecutionGraph>,
    work_environment: IntentExecutionGraph,
    last_ingested_project_hashes: BTreeMap<String, [u8; 32]>,
}

impl Default for FederatedConsensusEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FederatedConsensusEngine {
    /// Creates an empty [`FederatedConsensusEngine`] with a Level-3 `MetaFederation` root graph.
    pub fn new() -> Self {
        Self {
            arenas: BTreeMap::new(),
            synthesized_parents: BTreeMap::new(),
            work_environment: IntentExecutionGraph::with_arena(
                "work_environment",
                ArenaScope::MetaFederation,
                None,
                50.0,
            ),
            last_ingested_project_hashes: BTreeMap::new(),
        }
    }

    /// Merges `SessionTrajectoryDelta` entries from mounted `Session` arenas into their parent
    /// `Repository` arenas and emits provisional `ThesisNode` coalescing candidates.
    pub fn coalesce_mounted_sessions(
        &mut self,
        now_utc: u64,
    ) -> Vec<symbiote_core::ThesisCoalescingCandidate> {
        let session_deltas: Vec<(String, Vec<symbiote_core::SessionTrajectoryDelta>)> = self
            .arenas
            .values()
            .filter(|a| a.scope == ArenaScope::Session)
            .filter_map(|a| {
                let parent_id = a.parent_id.clone()?;
                Some((parent_id, a.graph.trajectory_history.clone()))
            })
            .collect();

        let mut repo_ids = Vec::new();
        for (parent_id, deltas) in session_deltas {
            if let Some(repo) = self.arenas.get_mut(&parent_id) {
                for delta in deltas {
                    let already_present = repo.graph.trajectory_history.iter().any(|existing| {
                        existing.session_id == delta.session_id
                            && existing.timestamp_utc == delta.timestamp_utc
                    });
                    if !already_present {
                        repo.graph.record_session_delta(delta);
                    }
                }
                if !repo_ids.contains(&parent_id) {
                    repo_ids.push(parent_id);
                }
            }
        }

        let mut candidates = Vec::new();
        for repo_id in repo_ids {
            if let Some(repo) = self.arenas.get_mut(&repo_id) {
                candidates.extend(repo.graph.coalesce_provisional_theses(now_utc));
            }
        }
        candidates
    }

    /// Returns the total number of explicitly mounted arenas across `Session`, `Repository`, and `Project`.
    pub fn mounted_arena_count(&self) -> usize {
        self.arenas.len()
    }

    /// Mounts (or replaces) an arena at `scope` with an optional explicit `parent_id`.
    pub fn mount_arena(
        &mut self,
        arena_id: impl Into<String>,
        scope: ArenaScope,
        parent_id: Option<String>,
        mut graph: IntentExecutionGraph,
    ) {
        let arena_id = arena_id.into();
        let resolved_parent = parent_id
            .or_else(|| graph.parent_arena_id.clone())
            .filter(|p| !p.trim().is_empty());
        graph.arena_scope = scope;
        if graph.arena_id.trim().is_empty() {
            graph.arena_id = arena_id.clone();
        }
        if graph.parent_arena_id.is_none() {
            graph.parent_arena_id = resolved_parent.clone();
        }
        self.arenas.insert(
            arena_id.clone(),
            MountedArena {
                arena_id,
                scope,
                parent_id: resolved_parent,
                graph,
                binary_path: None,
            },
        );
    }

    /// Mounts an arena associated with an on-disk `.symbiote/*.bin` path.
    pub fn mount_arena_with_path(
        &mut self,
        arena_id: impl Into<String>,
        scope: ArenaScope,
        parent_id: Option<String>,
        mut graph: IntentExecutionGraph,
        path: PathBuf,
    ) {
        let arena_id = arena_id.into();
        let resolved_parent = parent_id
            .or_else(|| graph.parent_arena_id.clone())
            .filter(|p| !p.trim().is_empty());
        graph.arena_scope = scope;
        if graph.arena_id.trim().is_empty() {
            graph.arena_id = arena_id.clone();
        }
        if graph.parent_arena_id.is_none() {
            graph.parent_arena_id = resolved_parent.clone();
        }
        self.arenas.insert(
            arena_id.clone(),
            MountedArena {
                arena_id,
                scope,
                parent_id: resolved_parent,
                graph,
                binary_path: Some(path),
            },
        );
    }

    /// Loads and mounts a portable `.symbiote/*.bin` graph file using its embedded `arena_scope`
    /// and `parent_arena_id` (unless overridden).
    pub fn mount_arena_from_file(
        &mut self,
        arena_id: impl Into<String>,
        parent_override: Option<String>,
        path: &Path,
    ) -> Result<(), ExocortexError> {
        let graph = load_project_graph_bin(path)?;
        let scope = graph.arena_scope;
        self.mount_arena_with_path(arena_id, scope, parent_override, graph, path.to_path_buf());
        Ok(())
    }

    /// Persists a mounted arena graph to `path`.
    pub fn save_arena_to_file(&self, arena_id: &str, path: &Path) -> Result<(), ExocortexError> {
        let arena = self
            .arenas
            .get(arena_id)
            .ok_or_else(|| ExocortexError::IoError(format!("Arena '{arena_id}' is not mounted")))?;
        save_project_graph_bin(&arena.graph, path)
    }

    /// Unmounts an arena, returning its graph if present.
    pub fn unmount_arena(&mut self, arena_id: &str) -> Option<IntentExecutionGraph> {
        self.arenas.remove(arena_id).map(|m| m.graph)
    }

    /// Returns a read-only reference to a mounted or synthesized arena graph.
    pub fn arena_graph(&self, arena_id: &str) -> Option<&IntentExecutionGraph> {
        self.arenas
            .get(arena_id)
            .map(|m| &m.graph)
            .or_else(|| self.synthesized_parents.get(arena_id))
    }

    /// Returns a mutable reference to an explicitly mounted arena graph.
    pub fn arena_graph_mut(&mut self, arena_id: &str) -> Option<&mut IntentExecutionGraph> {
        self.arenas.get_mut(arena_id).map(|m| &mut m.graph)
    }

    /// Returns the filesystem path associated with a mounted arena graph, if any.
    pub fn arena_binary_path(&self, arena_id: &str) -> Option<&Path> {
        self.arenas
            .get(arena_id)
            .and_then(|m| m.binary_path.as_deref())
    }

    /// Returns the Level-3 `MetaFederation` root graph maintained by the engine.
    pub fn work_environment_graph(&self) -> &IntentExecutionGraph {
        &self.work_environment
    }

    /// Convenience helper mounting a Level-0 `Session` graph under `repo_id`.
    pub fn mount_session(
        &mut self,
        session_id: impl Into<String>,
        repo_id: impl Into<String>,
        graph: IntentExecutionGraph,
    ) {
        self.mount_arena(session_id, ArenaScope::Session, Some(repo_id.into()), graph);
    }

    /// Convenience helper mounting a Level-1 `Repository` graph under `project_id`.
    pub fn mount_repository(
        &mut self,
        repo_id: impl Into<String>,
        project_id: impl Into<String>,
        graph: IntentExecutionGraph,
    ) {
        self.mount_arena(
            repo_id,
            ArenaScope::Repository,
            Some(project_id.into()),
            graph,
        );
    }

    /// Convenience helper mounting a Level-2 `Project` graph under `environment_id`.
    pub fn mount_project(
        &mut self,
        project_id: impl Into<String>,
        environment_id: impl Into<String>,
        graph: IntentExecutionGraph,
    ) {
        self.mount_arena(
            project_id,
            ArenaScope::Project,
            Some(environment_id.into()),
            graph,
        );
    }

    /// Auto-discovers `.symbiote/` session graphs, the current workspace graph, and ancestor
    /// project/work-environment graphs on disk, returning the number of newly mounted arenas.
    pub fn discover_hierarchy(&mut self, workspace_root: &Path) -> Result<usize, ExocortexError> {
        let mut mounted = 0usize;

        let local_symbiote = workspace_root.join(".symbiote");
        let sessions_dir = local_symbiote.join("sessions");
        let local_bin = local_symbiote.join("project_graph.bin");

        let mut local_id = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("local_repo")
            .to_string();

        if local_bin.is_file() {
            if let Ok(graph) = load_project_graph_bin(&local_bin) {
                local_id = graph.resolved_arena_id();
                self.mount_arena_with_path(
                    local_id.clone(),
                    graph.arena_scope,
                    graph.parent_arena_id.clone(),
                    graph,
                    local_bin.clone(),
                );
                mounted += 1;
            }
        }

        if sessions_dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&sessions_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("bin") {
                        if let Ok(mut graph) = load_project_graph_bin(&path) {
                            graph.arena_scope = ArenaScope::Session;
                            let sess_id = if graph.arena_id.trim().is_empty() {
                                path.file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("session")
                                    .to_string()
                            } else {
                                graph.resolved_arena_id()
                            };
                            let parent = graph
                                .parent_arena_id
                                .clone()
                                .unwrap_or_else(|| local_id.clone());
                            self.mount_arena_with_path(
                                sess_id,
                                ArenaScope::Session,
                                Some(parent),
                                graph,
                                path,
                            );
                            mounted += 1;
                        }
                    }
                }
            }
        }

        // Walk ancestors looking for parent Project / MetaFederation graphs
        let mut cursor = workspace_root.parent();
        while let Some(dir) = cursor {
            let parent_bin = dir.join(".symbiote").join("project_graph.bin");
            if parent_bin.is_file() {
                if let Ok(mut graph) = load_project_graph_bin(&parent_bin) {
                    if graph.arena_scope == ArenaScope::Repository {
                        graph.arena_scope = ArenaScope::Project;
                    }
                    let id = if graph.arena_id.trim().is_empty() {
                        dir.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("parent_project")
                            .to_string()
                    } else {
                        graph.resolved_arena_id()
                    };
                    if !self.arenas.contains_key(&id) {
                        self.mount_arena_with_path(
                            id,
                            graph.arena_scope,
                            graph.parent_arena_id.clone(),
                            graph,
                            parent_bin,
                        );
                        mounted += 1;
                    }
                }
            }
            let env_bin = dir.join(".symbiote").join("environment_graph.bin");
            if env_bin.is_file() {
                if let Ok(mut graph) = load_project_graph_bin(&env_bin) {
                    graph.arena_scope = ArenaScope::MetaFederation;
                    self.work_environment = graph;
                    break;
                }
            }
            cursor = dir.parent();
        }

        Ok(mounted)
    }

    /// Recursively distills and rolls up all mounted arenas bottom-up (`Session -> Repository -> Project -> MetaFederation`),
    /// detecting bottlenecks and cross-boundary drift at every tier.
    pub fn synchronize_and_evaluate(&mut self) -> FederatedAlignmentReport {
        if self.arenas.is_empty() {
            self.synthesized_parents.clear();
            return FederatedAlignmentReport {
                environment_bottleneck: self.work_environment.slice_bottleneck(),
                ..FederatedAlignmentReport::default()
            };
        }

        // Build working copies of mounted arenas so child roll-ups accumulate cleanly each evaluation.
        let mut working: BTreeMap<String, MountedArena> = self.arenas.clone();
        let mut synthesized: BTreeMap<String, IntentExecutionGraph> = BTreeMap::new();
        let mut layer_summaries: Vec<ArenaTrajectorySummary> = Vec::new();
        let mut drift_warnings: Vec<CrossProjectDriftWarning> = Vec::new();

        // Roll up Session (0) -> Repository (1) -> Project (2) -> MetaFederation (3)
        for level_scope in [
            ArenaScope::Session,
            ArenaScope::Repository,
            ArenaScope::Project,
        ] {
            let level_ids: Vec<String> = working
                .values()
                .filter(|m| m.scope == level_scope)
                .map(|m| m.arena_id.clone())
                .collect();

            if level_ids.is_empty() {
                continue;
            }

            let mut grouped_by_parent: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for aid in &level_ids {
                let arena = &working[aid];
                let parent_id =
                    arena
                        .parent_id
                        .clone()
                        .unwrap_or_else(|| match level_scope.parent_scope() {
                            Some(ArenaScope::Repository) => "default_repository".to_string(),
                            Some(ArenaScope::Project) => "default_project".to_string(),
                            _ => self.work_environment.resolved_arena_id(),
                        });
                grouped_by_parent
                    .entry(parent_id)
                    .or_default()
                    .push(aid.clone());
            }

            for (parent_id, child_ids) in grouped_by_parent {
                let Some(parent_scope) = level_scope.parent_scope() else {
                    continue;
                };

                let summaries: Vec<ArenaTrajectorySummary> = child_ids
                    .iter()
                    .map(|cid| working[cid].graph.distill_summary(parent_scope))
                    .collect();

                if parent_scope == ArenaScope::MetaFederation {
                    for summary in &summaries {
                        let hash = working[&summary.arena_id].graph.compute_state_hash();
                        if self.last_ingested_project_hashes.get(&summary.arena_id) != Some(&hash) {
                            self.work_environment.ingest_summary(summary);
                            self.last_ingested_project_hashes
                                .insert(summary.arena_id.clone(), hash);
                        }
                        layer_summaries.push(summary.clone());
                    }
                    continue;
                }

                // Target parent is either explicitly mounted or synthesized for this evaluation pass.
                if let Some(existing_parent) = working.get_mut(&parent_id) {
                    for summary in &summaries {
                        existing_parent.graph.ingest_summary(summary);
                    }
                } else {
                    let domain_cat = summaries.iter().find_map(|s| s.domain_category);
                    let churn_threshold = child_ids
                        .iter()
                        .map(|cid| working[cid].graph.churn_threshold)
                        .filter(|&t| t > 0.0)
                        .fold(f32::INFINITY, f32::min);
                    let churn_threshold = if churn_threshold.is_finite() {
                        churn_threshold
                    } else {
                        50.0
                    };

                    let mut parent_graph = IntentExecutionGraph::with_arena(
                        parent_id.clone(),
                        parent_scope,
                        domain_cat,
                        churn_threshold,
                    );
                    for summary in &summaries {
                        parent_graph.ingest_summary(summary);
                    }
                    let parent_summary = parent_graph.distill_summary(
                        parent_scope
                            .parent_scope()
                            .unwrap_or(ArenaScope::MetaFederation),
                    );
                    if let Some(ref slice) = parent_summary.active_bottleneck {
                        let member_refs: Vec<&MountedArena> =
                            child_ids.iter().map(|cid| &working[cid]).collect();
                        drift_warnings.push(build_parent_drift_warning(
                            &parent_id,
                            &member_refs,
                            slice,
                        ));
                    }
                    if parent_scope != ArenaScope::Project {
                        layer_summaries.push(parent_summary);
                    }

                    let grand_parent = if parent_scope == ArenaScope::Repository {
                        Some("default_project".to_string())
                    } else {
                        Some(self.work_environment.resolved_arena_id())
                    };
                    synthesized.insert(parent_id.clone(), parent_graph.clone());
                    working.insert(
                        parent_id.clone(),
                        MountedArena {
                            arena_id: parent_id,
                            scope: parent_scope,
                            parent_id: grand_parent,
                            graph: parent_graph,
                            binary_path: None,
                        },
                    );
                }
            }
        }

        // Also check explicitly mounted Project arenas whose summaries were not yet surfaced in drift_warnings
        for arena in working.values().filter(|a| a.scope == ArenaScope::Project) {
            if synthesized.contains_key(&arena.arena_id) {
                continue;
            }
            if let Some(ref slice) = arena.graph.slice_bottleneck() {
                let children: Vec<&MountedArena> = working
                    .values()
                    .filter(|c| c.parent_id.as_deref() == Some(&arena.arena_id))
                    .collect();
                drift_warnings.push(build_parent_drift_warning(
                    &arena.arena_id,
                    &children,
                    slice,
                ));
            }
        }

        self.synthesized_parents = synthesized;

        let mounted_arena_count = self.arenas.len();
        let session_count = self
            .arenas
            .values()
            .filter(|a| a.scope == ArenaScope::Session)
            .count();
        let repository_count = self
            .arenas
            .values()
            .filter(|a| a.scope == ArenaScope::Repository)
            .count();
        let project_count = self
            .arenas
            .values()
            .filter(|a| a.scope == ArenaScope::Project)
            .count()
            .max(
                self.synthesized_parents
                    .values()
                    .filter(|g| g.arena_scope == ArenaScope::Project)
                    .count(),
            );

        let mean_eta = self
            .arenas
            .values()
            .map(|m| m.graph.mean_convergence_eta())
            .sum::<f32>()
            / mounted_arena_count as f32;

        let thesis_arenas: Vec<f32> = self
            .arenas
            .values()
            .filter(|m| !m.graph.theses.is_empty())
            .map(|m| m.graph.mean_crystallization_theta())
            .collect();
        let mean_theta = if thesis_arenas.is_empty() {
            if layer_summaries.is_empty() {
                0.0
            } else {
                layer_summaries
                    .iter()
                    .map(|c| c.mean_crystallization_theta)
                    .sum::<f32>()
                    / layer_summaries.len() as f32
            }
        } else {
            thesis_arenas.iter().sum::<f32>() / thesis_arenas.len() as f32
        };

        let environment_bottleneck = self.work_environment.slice_bottleneck();
        if let Some(ref env_slice) = environment_bottleneck {
            if let ChurnSignature::OscillatingConflict {
                conflicting_intent_a,
                conflicting_intent_b,
                ..
            } = &env_slice.churn_signature
            {
                drift_warnings.push(CrossProjectDriftWarning {
                    category_id: self.work_environment.resolved_arena_id(),
                    drift_kind: CrossProjectDriftKind::CrossDomainStrain,
                    summary: format!(
                        "Cross-project trajectory collision: {conflicting_intent_a} <-> {conflicting_intent_b}"
                    ),
                    implicated_projects: Vec::new(),
                    churn_signature: env_slice.churn_signature.clone(),
                    bottleneck: Some(env_slice.clone()),
                });
            }
        }

        let conflict_penalty: f32 = drift_warnings
            .iter()
            .map(|w| match w.drift_kind {
                CrossProjectDriftKind::BoundaryShockwave
                | CrossProjectDriftKind::OscillatingConflict
                | CrossProjectDriftKind::CrossDomainStrain => 0.25,
                CrossProjectDriftKind::BlindDrift => 0.15,
                CrossProjectDriftKind::LowTrajectoryAlignment => 0.10,
            })
            .sum();

        let base_alignment = if thesis_arenas.is_empty() {
            mean_eta
        } else {
            0.55 * mean_eta + 0.45 * mean_theta
        };
        let trajectory_alignment_score = (base_alignment - conflict_penalty).clamp(0.0, 1.0);

        if trajectory_alignment_score < 0.50 && drift_warnings.is_empty() {
            drift_warnings.push(CrossProjectDriftWarning {
                category_id: "work_environment".to_string(),
                drift_kind: CrossProjectDriftKind::LowTrajectoryAlignment,
                summary: format!(
                    "Low recursive trajectory alignment ({trajectory_alignment_score:.2}, mean eta={mean_eta:.2})"
                ),
                implicated_projects: self.arenas.keys().cloned().collect(),
                churn_signature: ChurnSignature::LeafRefinement,
                bottleneck: None,
            });
        }

        FederatedAlignmentReport {
            mounted_arena_count,
            session_count,
            repository_count,
            project_count,
            trajectory_alignment_score,
            mean_convergence_eta: mean_eta.clamp(0.0, 1.0),
            mean_crystallization_theta: mean_theta.clamp(0.0, 1.0),
            layer_summaries,
            drift_warnings,
            environment_bottleneck,
            ripple_queue: self.work_environment.compute_boundary_ripple_queue(),
        }
    }

    /// Rolls up all mounted arenas into an external `MetaFederation` graph, preserving zero leaf bloat.
    pub fn rollup_into_environment_graph(
        &mut self,
        target_env_graph: &mut IntentExecutionGraph,
    ) -> FederatedAlignmentReport {
        target_env_graph.arena_scope = ArenaScope::MetaFederation;
        if target_env_graph.arena_id.trim().is_empty() {
            target_env_graph.arena_id = "work_environment".to_string();
        }
        let mut report = self.synchronize_and_evaluate();
        for summary in &report.layer_summaries {
            if summary.arena_scope == ArenaScope::Project
                || (summary.arena_scope == ArenaScope::Repository && report.project_count == 0)
            {
                target_env_graph.ingest_summary(summary);
            }
        }
        let target_bottleneck = target_env_graph.slice_bottleneck();
        if let Some(ref env_slice) = target_bottleneck {
            if let ChurnSignature::OscillatingConflict {
                conflicting_intent_a,
                conflicting_intent_b,
                ..
            } = &env_slice.churn_signature
            {
                if !report
                    .drift_warnings
                    .iter()
                    .any(|w| w.drift_kind == CrossProjectDriftKind::CrossDomainStrain)
                {
                    report.drift_warnings.push(CrossProjectDriftWarning {
                        category_id: target_env_graph.resolved_arena_id(),
                        drift_kind: CrossProjectDriftKind::CrossDomainStrain,
                        summary: format!(
                            "Cross-project trajectory collision: {conflicting_intent_a} <-> {conflicting_intent_b}"
                        ),
                        implicated_projects: Vec::new(),
                        churn_signature: env_slice.churn_signature.clone(),
                        bottleneck: Some(env_slice.clone()),
                    });
                }
            }
        }
        report.environment_bottleneck = target_bottleneck;
        report
    }
}

fn build_parent_drift_warning(
    parent_id: &str,
    members: &[&MountedArena],
    slice: &BottleneckSlice,
) -> CrossProjectDriftWarning {
    let mut implicated_projects = Vec::new();
    match &slice.churn_signature {
        ChurnSignature::BoundaryShockwave {
            source_contract_id,
            impacted_downstream_ids,
        } => {
            for m in members {
                let owns_contract = m
                    .graph
                    .artifacts
                    .iter()
                    .any(|a| &a.artifact_id == source_contract_id);
                let proxy_token = format!("arena:{}", m.arena_id);
                let is_downstream = impacted_downstream_ids.contains(&proxy_token)
                    || m.graph.scopes.iter().any(|s| {
                        s.upstream_contract_dependencies
                            .contains(source_contract_id)
                    })
                    || m.graph
                        .artifacts
                        .iter()
                        .any(|a| impacted_downstream_ids.contains(&a.artifact_id));
                if (owns_contract || is_downstream) && !implicated_projects.contains(&m.arena_id) {
                    implicated_projects.push(m.arena_id.clone());
                }
            }
        }
        ChurnSignature::OscillatingConflict {
            conflicting_intent_a,
            conflicting_intent_b,
            contested_artifact_id,
        } => {
            for m in members {
                let touches_intent = m.graph.intents.iter().any(|i| {
                    &i.intent_id == conflicting_intent_a || &i.intent_id == conflicting_intent_b
                });
                let touches_art = m
                    .graph
                    .artifacts
                    .iter()
                    .any(|a| &a.artifact_id == contested_artifact_id);
                if (touches_intent || touches_art) && !implicated_projects.contains(&m.arena_id) {
                    implicated_projects.push(m.arena_id.clone());
                }
            }
        }
        ChurnSignature::BlindDrift | ChurnSignature::LeafRefinement => {
            for m in members {
                if m.graph.slice_bottleneck().is_some()
                    && !implicated_projects.contains(&m.arena_id)
                {
                    implicated_projects.push(m.arena_id.clone());
                }
            }
        }
    }

    if implicated_projects.is_empty() {
        implicated_projects = members.iter().map(|m| m.arena_id.clone()).collect();
    }

    let drift_kind = match &slice.churn_signature {
        ChurnSignature::BoundaryShockwave { .. } => CrossProjectDriftKind::BoundaryShockwave,
        ChurnSignature::OscillatingConflict { .. } => CrossProjectDriftKind::OscillatingConflict,
        ChurnSignature::BlindDrift => CrossProjectDriftKind::BlindDrift,
        ChurnSignature::LeafRefinement => CrossProjectDriftKind::LowTrajectoryAlignment,
    };

    CrossProjectDriftWarning {
        category_id: parent_id.to_string(),
        drift_kind,
        summary: format!(
            "[{parent_id}] {:?} on '{}': {} (eta={:.2}, theta={:.2})",
            drift_kind,
            slice.artifact_label,
            slice.intent_label,
            slice.mean_convergence_eta,
            slice.thesis_crystallization_theta
        ),
        implicated_projects,
        churn_signature: slice.churn_signature.clone(),
        bottleneck: Some(slice.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symbiote_core::{
        ArtifactNode, DomainId, GraphDelta, IntentLifecycleState, IntentNode, InvariantStatus,
        SessionTrajectoryDelta, VerificationNode, VerificationStatus,
    };

    #[test]
    fn binary_roundtrip_and_corruption_checks() {
        let mut graph = IntentExecutionGraph::with_arena(
            "repo_test_bin",
            ArenaScope::Repository,
            Some(DomainId::Architecture),
            25.0,
        )
        .with_parent("project_core");
        crate::commit_graph_delta(
            &mut graph,
            "fed_test",
            100,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "i1".to_string(),
                    label: "Ship bin format".to_string(),
                    domain_slot: DomainId::Architecture,
                    deadline_window_active: true,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "a1".to_string(),
                    label: "src/lib.rs".to_string(),
                    linked_intent_ids: vec!["i1".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();

        let mut encoded = encode_project_graph_bin(&graph).unwrap();
        let decoded = decode_project_graph_bin(&encoded).unwrap();
        assert_eq!(decoded, graph);

        // Tamper payload byte -> CRC mismatch error
        let last = encoded.len() - 1;
        encoded[last] ^= 0x01;
        assert!(decode_project_graph_bin(&encoded).is_err());

        // Invalid magic -> rejected
        assert!(decode_project_graph_bin(b"BAD!!\x00\x00\x00\x00{}").is_err());
        assert!(decode_project_graph_bin(b"short").is_err());

        // Oversized file -> rejected before reading unbounded bytes
        let oversized_path =
            std::env::temp_dir().join(format!("symbiote_oversized_{}.bin", std::process::id()));
        let file = fs::File::create(&oversized_path).unwrap();
        file.set_len((MAX_PROJECT_GRAPH_BIN_BYTES + 1) as u64)
            .unwrap();
        drop(file);
        let load_err = load_project_graph_bin(&oversized_path);
        let _ = fs::remove_file(&oversized_path);
        assert!(load_err.is_err());
    }

    #[test]
    fn engine_mount_unmount_and_recursive_four_layer_evaluation() {
        let mut engine = FederatedConsensusEngine::new();
        let empty_rep = engine.synchronize_and_evaluate();
        assert_eq!(empty_rep.mounted_arena_count, 0);
        assert!((empty_rep.trajectory_alignment_score - 1.0).abs() < 1e-6);

        let mut session = IntentExecutionGraph::with_arena(
            "sess_alpha",
            ArenaScope::Session,
            Some(DomainId::Implementation),
            15.0,
        );
        crate::commit_graph_delta(
            &mut session,
            "fed_test",
            100,
            GraphDelta {
                upserted_intents: vec![IntentNode {
                    intent_id: "i_api".into(),
                    label: "Stabilize API".into(),
                    domain_slot: DomainId::Implementation,
                    lifecycle_state: IntentLifecycleState::StrictContract,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_api".into(),
                    label: "src/api.rs".into(),
                    linked_intent_ids: vec!["i_api".into()],
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_api".into(),
                    label: "cargo test api".into(),
                    linked_artifact_id: "art_api".into(),
                    status: VerificationStatus::Untested,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
        session.record_session_delta(SessionTrajectoryDelta {
            session_id: "sess_alpha".into(),
            timestamp_utc: 100,
            active_intent_id: "i_api".into(),
            touched_artifact_ids: vec!["art_api".into()],
            boundary_churn: 0.0,
            leaf_churn: 60.0,
            verification_outcome: InvariantStatus::UnverifiedChurn,
            session_eta: 0.30,
            ..Default::default()
        });

        let repo = IntentExecutionGraph::with_arena(
            "repo_api",
            ArenaScope::Repository,
            Some(DomainId::Implementation),
            15.0,
        );
        let proj = IntentExecutionGraph::with_arena(
            "project_platform",
            ArenaScope::Project,
            Some(DomainId::Architecture),
            15.0,
        );

        engine.mount_session("sess_alpha", "repo_api", session);
        engine.mount_repository("repo_api", "project_platform", repo);
        engine.mount_project("project_platform", "work_environment", proj);
        assert_eq!(engine.mounted_arena_count(), 3);

        let rep = engine.synchronize_and_evaluate();
        assert_eq!(rep.mounted_arena_count, 3);
        assert_eq!(rep.session_count, 1);
        assert_eq!(rep.repository_count, 1);
        assert_eq!(rep.project_count, 1);
        assert!(!rep.drift_warnings.is_empty());
        assert!(engine.work_environment_graph().slice_bottleneck().is_some());

        assert!(engine.unmount_arena("sess_alpha").is_some());
        assert_eq!(engine.mounted_arena_count(), 2);
    }
}
