//! 3-Ring `EnvInterposer` coordinating Ring 1 (MCP + `.symbiote/active_lens.md`),
//! Ring 2 (`$PATH` shims with `stderr` `[EXOCORTEX GATE]` injection, `git commit` veto,
//! and auto-unlock on passing test exit 0), and Ring 3 (passive `notify` FS watcher +
//! OS read-only locks with `.symbiote/permission_lease.json` crash recovery).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use symbiote_core::{
    ArtifactNode, ArtifactRole, CandidateGraphDelta, CommitAuthority, GraphDelta,
    IntentExecutionGraph, InvariantStatus, SessionTrajectoryDelta, VerificationStatus,
};

use crate::drivers::{ExocortexError, WorkstationArenaDriver};
use crate::federation::{load_project_graph_bin, save_project_graph_bin};
use crate::fs_locks::{
    is_test_or_verification_file, recover_or_release_all_locks, WorkspaceLockManager,
};
use crate::host::ExocortexHost;
use crate::kernel::{ClearanceGate, ExocortexConfig, ExocortexDirective};

/// Mandatory prefix injected onto `stderr` whenever a Ring-2 `$PATH` shim vetoes a command.
pub const EXOCORTEX_GATE_PREFIX: &str = "[EXOCORTEX GATE]";

/// Deterministic exit code emitted when a Ring-2 shim vetoes a guarded command (e.g., `git commit`).
pub const SHIM_VETO_EXIT_CODE: i32 = 73;

/// Default commands interposed when installing Ring-2 `$PATH` shims.
pub const DEFAULT_SHIM_COMMANDS: &[&str] = &["git", "cargo", "pytest", "npm", "npx"];

/// Result of executing a command through a Ring-2 `$PATH` shim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShimExecutionResult {
    pub exit_code: i32,
    pub vetoed: bool,
    pub gate_message: Option<String>,
    pub unlocked_files: Vec<PathBuf>,
}

/// Unified 3-Ring environment interposer (`Ring 1` + `Ring 2` + `Ring 3`).
pub struct EnvInterposer {
    pub workspace_root: PathBuf,
    pub host: ExocortexHost,
    pub lock_manager: WorkspaceLockManager,
}

impl EnvInterposer {
    /// Opens an [`EnvInterposer`] rooted at `workspace_root` with Ring-1 MCP,
    /// Ring-2 shim coordination, and Ring-3 OS read-only lock management wired.
    pub fn new(workspace_root: PathBuf, config: ExocortexConfig) -> Self {
        let driver = WorkstationArenaDriver::with_workspace_root(workspace_root.clone());
        let lock_manager = WorkspaceLockManager::new(workspace_root.clone());
        Self {
            workspace_root,
            host: ExocortexHost::new(config, driver),
            lock_manager,
        }
    }

    pub fn graph_path(&self) -> PathBuf {
        self.workspace_root
            .join(".symbiote")
            .join("project_graph.bin")
    }

    pub fn lens_path(&self) -> PathBuf {
        self.workspace_root.join(".symbiote").join("active_lens.md")
    }

    /// Ring 1 + Ring 3 synchronization: evaluates the directive, refreshes `.symbiote/active_lens.md`,
    /// and engages or releases OS read-only locks in `.symbiote/permission_lease.json`.
    pub fn synchronize(
        &mut self,
        graph: &IntentExecutionGraph,
        now_utc: u64,
    ) -> Result<ExocortexDirective, ExocortexError> {
        let (directive, _) =
            self.host
                .tick_and_realize(now_utc, graph, graph.mean_convergence_eta(), None)?;
        self.lock_manager.sync_with_directive(&directive, graph)?;
        Ok(directive)
    }

    /// Ring 2 helper: installs cross-platform `$PATH` shims forwarding to `symbioted_bin`.
    pub fn install_shims(
        &self,
        shim_dir: &Path,
        symbioted_bin: &Path,
        commands: &[&str],
    ) -> Result<Vec<PathBuf>, ExocortexError> {
        install_path_shims(shim_dir, symbioted_bin, &self.workspace_root, commands)
    }

    /// Ring 3 helper: starts a passive filesystem watcher ignoring `.git/`, `.symbiote/`, and `target/`.
    pub fn start_watcher(&self) -> Result<PassiveFsWatcher, ExocortexError> {
        PassiveFsWatcher::start(self.workspace_root.clone())
    }
}

/// Installs cross-platform Ring-2 `$PATH` shim wrappers inside `shim_dir`.
pub fn install_path_shims(
    shim_dir: &Path,
    symbioted_bin: &Path,
    workspace_root: &Path,
    commands: &[&str],
) -> Result<Vec<PathBuf>, ExocortexError> {
    fs::create_dir_all(shim_dir).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut created = Vec::new();
    let bin_str = symbioted_bin.to_string_lossy();
    let ws_str = workspace_root.to_string_lossy();

    for &cmd in commands {
        let clean = cmd.trim();
        if clean.is_empty() || clean.contains('/') || clean.contains('\\') {
            return Err(ExocortexError::IoError(format!(
                "Invalid shim command name '{cmd}'"
            )));
        }

        #[cfg(windows)]
        {
            let shim_path = shim_dir.join(format!("{clean}.cmd"));
            let script = format!(
                "@echo off\r\n\"{bin_str}\" shim {clean} --workspace \"{ws_str}\" --shim-dir \"{}\" -- %*\r\n",
                shim_dir.to_string_lossy()
            );
            fs::write(&shim_path, script).map_err(|e| ExocortexError::IoError(e.to_string()))?;
            created.push(shim_path);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let shim_path = shim_dir.join(clean);
            let script = format!(
                "#!/usr/bin/env sh\nexec \"{bin_str}\" shim {clean} --workspace \"{ws_str}\" --shim-dir \"{}\" -- \"$@\"\n",
                shim_dir.to_string_lossy()
            );
            fs::write(&shim_path, script).map_err(|e| ExocortexError::IoError(e.to_string()))?;
            let mut perms = fs::metadata(&shim_path)
                .map_err(|e| ExocortexError::IoError(e.to_string()))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&shim_path, perms)
                .map_err(|e| ExocortexError::IoError(e.to_string()))?;
            created.push(shim_path);
        }

        #[cfg(not(any(windows, unix)))]
        {
            let shim_path = shim_dir.join(clean);
            let script = format!(
                "#!/usr/bin/env sh\nexec \"{bin_str}\" shim {clean} --workspace \"{ws_str}\" --shim-dir \"{}\" -- \"$@\"\n",
                shim_dir.to_string_lossy()
            );
            fs::write(&shim_path, script).map_err(|e| ExocortexError::IoError(e.to_string()))?;
            created.push(shim_path);
        }
    }
    Ok(created)
}

/// Returns `true` when `command` + `args` represents a guarded commit mutation (`git commit`).
pub fn is_guarded_commit_command(command: &str, args: &[String]) -> bool {
    let base = command
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(command)
        .to_ascii_lowercase();
    let is_git = base == "git" || base == "git.exe" || base == "git.cmd";
    if !is_git {
        return false;
    }
    // Find first non-flag subcommand token (skipping `-C <dir>` / `-c k=v`).
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-C" || arg == "-c" || arg == "--git-dir" || arg == "--work-tree" {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return arg == "commit";
    }
    false
}

/// Returns `true` when `command` + `args` represents a verification / test command whose
/// exit code `0` clears active drift gates and unlocks Ring-3 read-only locks.
pub fn is_verification_test_command(command: &str, args: &[String]) -> bool {
    let base = command
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(command)
        .to_ascii_lowercase();
    let joined = args.join(" ").to_ascii_lowercase();
    match base.as_str() {
        "pytest" | "pytest.exe" | "vitest" | "jest" => true,
        "cargo" | "cargo.exe" => args
            .first()
            .is_some_and(|sub| matches!(sub.as_str(), "test" | "check" | "clippy" | "nextest")),
        "npm" | "npm.cmd" | "pnpm" | "yarn" => joined.contains("test") || joined.contains("check"),
        "go" | "go.exe" => args.first().is_some_and(|sub| sub == "test"),
        "symbiote-test-pass" => true,
        _ => joined.contains("cargo test") || joined.contains("pytest"),
    }
}

/// Executes a Ring-2 `$PATH` shim:
/// - Vetoes `git commit` with `[EXOCORTEX GATE]` on `stderr` and exit code `73` while a gate is active.
/// - Otherwise strips `shim_dir` from `PATH` and forwards execution to the real binary.
/// - On passing verification command (exit `0`), records a verified delta via [`CommitAuthority`],
///   refreshes `.symbiote/active_lens.md`, and auto-unlocks all Ring-3 read-only locks.
pub fn execute_shim(
    workspace_root: &Path,
    command: &str,
    args: &[String],
    shim_dir: Option<&Path>,
) -> Result<ShimExecutionResult, ExocortexError> {
    let graph_path = workspace_root.join(".symbiote").join("project_graph.bin");
    let now_utc = current_unix_secs();

    let mut graph = if graph_path.is_file() {
        load_project_graph_bin(&graph_path)?
    } else {
        IntentExecutionGraph::default()
    };

    let mut interposer =
        EnvInterposer::new(workspace_root.to_path_buf(), ExocortexConfig::default());
    let directive = interposer.synchronize(&graph, now_utc)?;

    let gate_active = !matches!(
        directive.clearance_gate,
        ClearanceGate::Unrestricted | ClearanceGate::AdvisoryFriction
    );

    if gate_active && is_guarded_commit_command(command, args) {
        let msg = format!(
            "{EXOCORTEX_GATE_PREFIX} git commit vetoed while gate is {:?}; run verification tests to unlock.",
            directive.clearance_gate
        );
        eprintln!("{msg}");
        return Ok(ShimExecutionResult {
            exit_code: SHIM_VETO_EXIT_CODE,
            vetoed: true,
            gate_message: Some(msg),
            unlocked_files: Vec::new(),
        });
    }

    let cleaned_path = strip_dir_from_path_env(env::var_os("PATH").unwrap_or_default(), shim_dir);
    let real_bin =
        resolve_executable_in_path(command, &cleaned_path, shim_dir).ok_or_else(|| {
            ExocortexError::IoError(format!("Unable to locate real binary for '{command}'"))
        })?;

    let status = Command::new(&real_bin)
        .args(args)
        .env("PATH", &cleaned_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| {
            ExocortexError::IoError(format!("Failed executing '{}': {e}", real_bin.display()))
        })?;

    let exit_code = status.code().unwrap_or(1);
    let mut unlocked_files = Vec::new();

    if exit_code == 0 && is_verification_test_command(command, args) {
        let ver_updates: Vec<(String, VerificationStatus, u64)> = graph
            .artifacts
            .iter()
            .filter(|a| a.accumulated_churn > 0.0)
            .map(|a| (a.artifact_id.clone(), VerificationStatus::Passing, now_utc))
            .collect();
        let touched_ids: Vec<String> = ver_updates.iter().map(|(id, _, _)| id.clone()).collect();
        let delta = GraphDelta {
            verification_status_updates: ver_updates,
            ..Default::default()
        };
        let candidate = CandidateGraphDelta::new("env_interposer:ring2_shim", now_utc, delta)
            .with_expected_parent(graph.canonical_symbolic_digest());
        if let Ok(verified) = CommitAuthority::verify(&graph, candidate, now_utc) {
            let _ = graph.commit(verified);
        }
        let active_intent_id = graph
            .intents
            .first()
            .map(|i| i.intent_id.clone())
            .unwrap_or_else(|| "intent:verified".to_string());
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: format!("shim-verify-{now_utc}"),
            timestamp_utc: now_utc,
            active_intent_id,
            touched_artifact_ids: touched_ids,
            boundary_churn: 0.0,
            leaf_churn: 0.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.95,
            ..Default::default()
        });
        save_project_graph_bin(&graph, &graph_path)?;
        unlocked_files = recover_or_release_all_locks(workspace_root)?;
        let _ = interposer.synchronize(&graph, now_utc)?;
    }

    Ok(ShimExecutionResult {
        exit_code,
        vetoed: false,
        gate_message: None,
        unlocked_files,
    })
}

/// Ring-3 passive filesystem watcher powered by `notify`.
pub struct PassiveFsWatcher {
    workspace_root: PathBuf,
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
}

impl PassiveFsWatcher {
    /// Starts observing file modifications under `workspace_root`.
    pub fn start(workspace_root: PathBuf) -> Result<Self, ExocortexError> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = RecommendedWatcher::new(
            move |res| {
                let _ = tx.send(res);
            },
            Config::default(),
        )
        .map_err(|e| ExocortexError::IoError(e.to_string()))?;

        watcher
            .watch(&workspace_root, RecursiveMode::Recursive)
            .map_err(|e| ExocortexError::IoError(e.to_string()))?;

        Ok(Self {
            workspace_root,
            _watcher: watcher,
            rx,
        })
    }

    /// Drains modified relative source file paths (ignoring `.git/`, `.symbiote/`, `target/`, and test files).
    pub fn drain_modified_source_paths(&self, wait: Duration) -> Vec<String> {
        let mut out = Vec::new();
        let first = self.rx.recv_timeout(wait).ok();
        let iter = first.into_iter().chain(self.rx.try_iter());
        for ev_res in iter {
            let Ok(ev) = ev_res else {
                continue;
            };
            if !matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_)) {
                continue;
            }
            for path in ev.paths {
                if let Ok(rel) = path.strip_prefix(&self.workspace_root) {
                    let rel_norm = rel.to_string_lossy().replace('\\', "/");
                    if should_ignore_rel_path(&rel_norm) || is_test_or_verification_file(&rel_norm)
                    {
                        continue;
                    }
                    if !out.contains(&rel_norm) {
                        out.push(rel_norm);
                    }
                }
            }
        }
        out
    }

    /// Applies detected source churn to `graph` via [`CommitAuthority`] and returns whether any update occurred.
    pub fn record_churn_for_paths(
        graph: &mut IntentExecutionGraph,
        rel_paths: &[String],
        churn_per_file: f32,
        now_utc: u64,
    ) -> Result<bool, ExocortexError> {
        if rel_paths.is_empty() {
            return Ok(false);
        }
        let mut upserted_artifacts = Vec::new();
        let mut artifact_churn_updates = Vec::new();
        for rel in rel_paths {
            let art_id = format!("art:{rel}");
            if graph.artifacts.iter().any(|a| a.artifact_id == art_id) {
                artifact_churn_updates.push((art_id, churn_per_file, 0.30, now_utc));
            } else {
                upserted_artifacts.push(ArtifactNode {
                    artifact_id: art_id,
                    label: rel.clone(),
                    role: ArtifactRole::InternalImplementation,
                    accumulated_churn: churn_per_file,
                    mean_convergence_eta: 0.30,
                    last_touched_at: now_utc,
                    ..Default::default()
                });
            }
        }
        let delta = GraphDelta {
            upserted_artifacts,
            artifact_churn_updates,
            ..Default::default()
        };
        let candidate = CandidateGraphDelta::new("env_interposer:ring3_watcher", now_utc, delta)
            .with_expected_parent(graph.canonical_symbolic_digest());
        let verified = CommitAuthority::verify(graph, candidate, now_utc).map_err(|e| {
            ExocortexError::IoError(format!("CommitAuthority rejected watcher delta: {e:?}"))
        })?;
        graph.commit(verified).map_err(|e| {
            ExocortexError::IoError(format!("Graph commit rejected watcher delta: {e:?}"))
        })?;
        Ok(true)
    }
}

fn should_ignore_rel_path(rel_norm: &str) -> bool {
    rel_norm.is_empty()
        || rel_norm.starts_with(".git/")
        || rel_norm == ".git"
        || rel_norm.starts_with(".symbiote/")
        || rel_norm == ".symbiote"
        || rel_norm.starts_with("target/")
        || rel_norm == "target"
        || rel_norm.contains("/.git/")
        || rel_norm.contains("/.symbiote/")
        || rel_norm.contains("/target/")
}

fn strip_dir_from_path_env(
    raw_path: std::ffi::OsString,
    shim_dir: Option<&Path>,
) -> std::ffi::OsString {
    let Some(target) = shim_dir else {
        return raw_path;
    };
    let target_canon = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let kept: Vec<PathBuf> = env::split_paths(&raw_path)
        .filter(|entry| {
            let entry_canon = fs::canonicalize(entry).unwrap_or_else(|_| entry.to_path_buf());
            entry_canon != target_canon
        })
        .collect();
    env::join_paths(kept).unwrap_or(raw_path)
}

fn resolve_executable_in_path(
    command: &str,
    cleaned_path: &std::ffi::OsStr,
    shim_dir: Option<&Path>,
) -> Option<PathBuf> {
    let direct = Path::new(command);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }
    let shim_canon = shim_dir.map(|d| fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()));
    #[cfg(windows)]
    let candidates: Vec<String> = {
        let lower = command.to_ascii_lowercase();
        if lower.ends_with(".exe") || lower.ends_with(".cmd") || lower.ends_with(".bat") {
            vec![command.to_string()]
        } else {
            vec![
                format!("{command}.exe"),
                format!("{command}.cmd"),
                format!("{command}.bat"),
                command.to_string(),
            ]
        }
    };
    #[cfg(not(windows))]
    let candidates: Vec<String> = vec![command.to_string()];

    for dir in env::split_paths(cleaned_path) {
        if let Some(ref sc) = shim_canon {
            let dc = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            if &dc == sc {
                continue;
            }
        }
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
