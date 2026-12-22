//! Cross-platform workspace file locking, crash recovery, and test-file exclusion (`mod_exocortex`).
//!
//! Isolates OS-specific read-only permissions behind `#[cfg(unix)]` (`0o444` via `PermissionsExt`)
//! and `#[cfg(windows)]` (`FILE_ATTRIBUTE_READONLY` via `Permissions::set_readonly`), while
//! persisting an atomic `.symbiote/permission_lease.json` manifest so crashed daemons can always
//! restore write permissions via [`recover_or_release_all_locks`].

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use symbiote_core::IntentExecutionGraph;

use crate::drivers::ExocortexError;
use crate::kernel::{ClearanceGate, ExocortexDirective};

/// Relative manifest path inside a governed workspace storing currently locked implementation files.
pub const PERMISSION_LEASE_REL_PATH: &str = ".symbiote/permission_lease.json";
/// Legacy alias kept for callers checking the old constant name.
pub const ACTIVE_LOCKS_REL_PATH: &str = PERMISSION_LEASE_REL_PATH;
const LEGACY_LOCKS_REL_PATH: &str = ".symbiote/active_locks.json";

/// Persisted record for a read-only locked implementation file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LockedFileRecord {
    pub relative_path: String,
    #[serde(default)]
    pub previous_unix_mode: Option<u32>,
}

/// On-disk manifest written atomically to `<workspace>/.symbiote/permission_lease.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveLockManifest {
    #[serde(default)]
    pub locked_files: Vec<LockedFileRecord>,
}

/// Returns `true` when `rel_path` identifies a test or verification file that must remain writable
/// even while implementation files are gated by [`ClearanceGate::RequireVerification`].
pub fn is_test_or_verification_file(rel_path: &str) -> bool {
    let norm = rel_path.trim().replace('\\', "/");
    let stripped = norm.trim_start_matches("./").to_ascii_lowercase();
    if stripped.is_empty() {
        return false;
    }
    if stripped.starts_with("tests/") || stripped.contains("/tests/") {
        return true;
    }
    let basename = stripped.rsplit('/').next().unwrap_or(&stripped);
    basename.starts_with("test_")
        || basename.ends_with("_test.rs")
        || basename.ends_with("_tests.rs")
        || basename.ends_with(".test.ts")
        || basename.ends_with(".test.tsx")
        || basename.ends_with(".test.js")
        || basename.ends_with(".test.jsx")
        || basename.ends_with(".spec.ts")
        || basename.ends_with(".spec.tsx")
        || basename.ends_with(".spec.js")
        || basename.ends_with(".spec.jsx")
}

/// Returns `true` if `path` currently has read-only file permissions.
pub fn is_file_readonly(path: &Path) -> Result<bool, ExocortexError> {
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Ok(meta.permissions().readonly())
}

#[cfg(unix)]
fn lock_file_readonly(path: &Path) -> Result<Option<u32>, ExocortexError> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut perms = meta.permissions();
    let prev_mode = perms.mode() & 0o777;
    perms.set_mode(0o444);
    fs::set_permissions(path, perms).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Ok(Some(prev_mode))
}

#[cfg(windows)]
fn lock_file_readonly(path: &Path) -> Result<Option<u32>, ExocortexError> {
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut perms = meta.permissions();
    perms.set_readonly(true);
    fs::set_permissions(path, perms).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Ok(None)
}

#[cfg(not(any(unix, windows)))]
fn lock_file_readonly(path: &Path) -> Result<Option<u32>, ExocortexError> {
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut perms = meta.permissions();
    perms.set_readonly(true);
    fs::set_permissions(path, perms).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Ok(None)
}

#[cfg(unix)]
fn unlock_file_writable(path: &Path, prev_mode: Option<u32>) -> Result<(), ExocortexError> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut perms = meta.permissions();
    let restored = prev_mode.unwrap_or(0o644) | 0o200;
    perms.set_mode(restored);
    fs::set_permissions(path, perms).map_err(|e| ExocortexError::IoError(e.to_string()))
}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn unlock_file_writable(path: &Path, _prev_mode: Option<u32>) -> Result<(), ExocortexError> {
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut perms = meta.permissions();
    perms.set_readonly(false);
    fs::set_permissions(path, perms).map_err(|e| ExocortexError::IoError(e.to_string()))
}

#[cfg(not(any(unix, windows)))]
#[allow(clippy::permissions_set_readonly_false)]
fn unlock_file_writable(path: &Path, _prev_mode: Option<u32>) -> Result<(), ExocortexError> {
    let meta = fs::metadata(path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let mut perms = meta.permissions();
    perms.set_readonly(false);
    fs::set_permissions(path, perms).map_err(|e| ExocortexError::IoError(e.to_string()))
}

/// Clears read-only permissions on `path` if it exists and is currently marked read-only so
/// atomic `fs::rename` replacements succeed consistently across Windows and Unix.
pub(crate) fn ensure_writable_for_replace(path: &Path) -> Result<(), ExocortexError> {
    if path.exists() && is_file_readonly(path)? {
        unlock_file_writable(path, None)?;
    }
    Ok(())
}

fn normalize_relative_path(raw: &str) -> Result<String, ExocortexError> {
    let normalized = raw.trim().replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return Err(ExocortexError::IoError(format!(
            "Refusing lock on non-relative path '{raw}'"
        )));
    }
    let mut segments = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    ExocortexError::IoError(format!("Non-UTF8 path segment in '{raw}'"))
                })?;
                if !s.is_empty() {
                    segments.push(s);
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(ExocortexError::IoError(format!(
                    "Refusing lock path outside workspace root: '{raw}'"
                )));
            }
        }
    }
    if segments.is_empty() {
        return Err(ExocortexError::IoError(format!(
            "Empty relative path '{raw}'"
        )));
    }
    Ok(segments.join("/"))
}

fn resolve_under_workspace(workspace_root: &Path, rel_norm: &str) -> PathBuf {
    let mut out = workspace_root.to_path_buf();
    for seg in rel_norm.split('/') {
        out.push(seg);
    }
    out
}

fn manifest_path_for(workspace_root: &Path) -> PathBuf {
    workspace_root
        .join(".symbiote")
        .join("permission_lease.json")
}

fn legacy_manifest_path_for(workspace_root: &Path) -> PathBuf {
    workspace_root.join(LEGACY_LOCKS_REL_PATH)
}

fn write_manifest_atomic(
    manifest_path: &Path,
    manifest: &ActiveLockManifest,
) -> Result<(), ExocortexError> {
    if let Some(parent) = manifest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    }
    ensure_writable_for_replace(manifest_path)?;
    let json =
        serde_json::to_vec_pretty(manifest).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    let tmp_path = manifest_path.with_extension("json.tmp");
    fs::write(&tmp_path, json).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    fs::rename(&tmp_path, manifest_path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    Ok(())
}

/// Restores write permissions on every file listed in `<workspace>/.symbiote/permission_lease.json`
/// (and legacy `.symbiote/permission_lease.json` if present) and deletes the manifest.
/// Safe to invoke after an abrupt daemon crash or on startup.
pub fn recover_or_release_all_locks(workspace_root: &Path) -> Result<Vec<PathBuf>, ExocortexError> {
    let mut unlocked = Vec::new();
    for manifest_path in [
        manifest_path_for(workspace_root),
        legacy_manifest_path_for(workspace_root),
    ] {
        if !manifest_path.is_file() {
            continue;
        }
        let raw = fs::read(&manifest_path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
        let manifest: ActiveLockManifest =
            serde_json::from_slice(&raw).map_err(|e| ExocortexError::IoError(e.to_string()))?;

        for rec in manifest.locked_files {
            if let Ok(rel_norm) = normalize_relative_path(&rec.relative_path) {
                let full = resolve_under_workspace(workspace_root, &rel_norm);
                if full.is_file() {
                    unlock_file_writable(&full, rec.previous_unix_mode)?;
                    if !unlocked.contains(&full) {
                        unlocked.push(full);
                    }
                }
            }
        }

        ensure_writable_for_replace(&manifest_path)?;
        fs::remove_file(&manifest_path).map_err(|e| ExocortexError::IoError(e.to_string()))?;
    }
    Ok(unlocked)
}

/// Cross-platform workspace file lock manager synchronized with [`ExocortexDirective`] gates.
#[derive(Clone, Debug)]
pub struct WorkspaceLockManager {
    workspace_root: PathBuf,
    manifest: ActiveLockManifest,
}

impl WorkspaceLockManager {
    /// Creates a new lock manager rooted at `workspace_root`, loading any existing crash manifest.
    pub fn new(workspace_root: PathBuf) -> Self {
        let mpath = manifest_path_for(&workspace_root);
        let manifest = if mpath.is_file() {
            fs::read(&mpath)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        } else {
            ActiveLockManifest::default()
        };
        Self {
            workspace_root,
            manifest,
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn manifest_path(&self) -> PathBuf {
        manifest_path_for(&self.workspace_root)
    }

    pub fn locked_relative_paths(&self) -> Vec<String> {
        self.manifest
            .locked_files
            .iter()
            .map(|r| r.relative_path.clone())
            .collect()
    }

    /// Locks an existing implementation file read-only on disk and records it in `.symbiote/permission_lease.json`.
    ///
    /// Returns `Ok(false)` without locking when `rel_path` is a test/verification file or does not exist.
    pub fn lock_implementation_file(&mut self, rel_path: &str) -> Result<bool, ExocortexError> {
        let rel_norm = normalize_relative_path(rel_path)?;
        if is_test_or_verification_file(&rel_norm) {
            return Ok(false);
        }
        let full = resolve_under_workspace(&self.workspace_root, &rel_norm);
        if !full.is_file() {
            return Ok(false);
        }

        if let Some(existing) = self
            .manifest
            .locked_files
            .iter()
            .find(|r| r.relative_path == rel_norm)
        {
            if !is_file_readonly(&full)? {
                let _ = lock_file_readonly(&full)?;
            }
            let _ = existing;
            return Ok(true);
        }

        let prev_mode = lock_file_readonly(&full)?;
        self.manifest.locked_files.push(LockedFileRecord {
            relative_path: rel_norm,
            previous_unix_mode: prev_mode,
        });
        write_manifest_atomic(&self.manifest_path(), &self.manifest)?;
        Ok(true)
    }

    /// Releases all active locks and removes `.symbiote/permission_lease.json`.
    pub fn release_all_locks(&mut self) -> Result<Vec<PathBuf>, ExocortexError> {
        let unlocked = recover_or_release_all_locks(&self.workspace_root)?;
        self.manifest.locked_files.clear();
        Ok(unlocked)
    }

    /// Synchronizes workspace file locks with the active [`ClearanceGate`] and Graph $C$ artifacts.
    pub fn sync_with_directive(
        &mut self,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> Result<Vec<String>, ExocortexError> {
        let should_lock = matches!(
            directive.clearance_gate,
            ClearanceGate::RequireVerification { .. }
                | ClearanceGate::RequireTheoryReconciliation { .. }
                | ClearanceGate::ReadOnlyHalt
                | ClearanceGate::EmergencyHalt { .. }
        );

        if !should_lock {
            let _ = self.release_all_locks()?;
            return Ok(Vec::new());
        }

        let verification_labels: BTreeSet<String> = graph
            .verifications
            .iter()
            .map(|v| v.label.replace('\\', "/"))
            .collect();

        let mut newly_locked = Vec::new();
        for art in &graph.artifacts {
            let norm = art.label.replace('\\', "/");
            if is_test_or_verification_file(&norm) || verification_labels.contains(&norm) {
                continue;
            }
            if let Ok(true) = self.lock_implementation_file(&norm) {
                newly_locked.push(norm);
            }
        }
        Ok(newly_locked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use symbiote_core::{
        ArtifactNode, ChurnSignature, DomainId, IntentLifecycleState, IntentNode, VerificationNode,
        VerificationStatus,
    };
    use uuid::Uuid;

    fn temp_workspace(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("symbiote_locks_{label}_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_file_lock_protects_implementation_keeps_tests_writable_and_recovers() {
        let ws = temp_workspace("cycle");
        let impl_file = ws.join("src").join("engine.rs");
        let test_file = ws.join("tests").join("engine_test.rs");
        fs::create_dir_all(impl_file.parent().unwrap()).unwrap();
        fs::create_dir_all(test_file.parent().unwrap()).unwrap();
        fs::write(&impl_file, "pub fn tick() -> u32 { 1 }\n").unwrap();
        fs::write(&test_file, "#[test] fn t() {}\n").unwrap();

        let mut graph = IntentExecutionGraph::new(10.0);
        graph.intents.push(IntentNode {
            intent_id: "i_engine".into(),
            label: "Engine".into(),
            domain_slot: DomainId::Implementation,
            lifecycle_state: IntentLifecycleState::StrictContract,
            deadline_window_active: true,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_engine".into(),
            label: "src/engine.rs".into(),
            linked_intent_ids: vec!["i_engine".into()],
            accumulated_churn: 25.0,
            mean_convergence_eta: 0.2,
            ..Default::default()
        });
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art_engine_test".into(),
            label: "tests/engine_test.rs".into(),
            linked_intent_ids: vec!["i_engine".into()],
            ..Default::default()
        });
        graph.verifications.push(VerificationNode {
            verification_id: "ver_engine".into(),
            label: "cargo test engine".into(),
            linked_artifact_id: "art_engine".into(),
            status: VerificationStatus::Untested,
            ..Default::default()
        });

        let mut kernel = crate::kernel::ExocortexKernel::default();
        let locked_dir = kernel.compute_directive(1_000, &graph, 0.20, None);
        assert!(matches!(
            locked_dir.clearance_gate,
            ClearanceGate::RequireVerification { .. }
        ));

        let mut locks = WorkspaceLockManager::new(ws.clone());
        locks.sync_with_directive(&locked_dir, &graph).unwrap();

        assert!(is_file_readonly(&impl_file).unwrap());
        assert!(OpenOptions::new().write(true).open(&impl_file).is_err());
        assert!(!is_file_readonly(&test_file).unwrap());
        assert!(OpenOptions::new().write(true).open(&test_file).is_ok());
        assert!(locks.manifest_path().is_file());

        // Simulated crash recovery without original WorkspaceLockManager instance
        let recovered = recover_or_release_all_locks(&ws).unwrap();
        assert_eq!(recovered.len(), 1);
        assert!(!is_file_readonly(&impl_file).unwrap());
        assert!(OpenOptions::new().write(true).open(&impl_file).is_ok());
        assert!(!locks.manifest_path().is_file());

        // Relock then unlock cleanly via Unrestricted directive
        let mut locks2 = WorkspaceLockManager::new(ws.clone());
        locks2.sync_with_directive(&locked_dir, &graph).unwrap();
        assert!(is_file_readonly(&impl_file).unwrap());

        graph.verifications[0].status = VerificationStatus::Passing;
        graph.artifacts[0].accumulated_churn = 0.0;
        let clean_dir = kernel.compute_directive(1_100, &graph, 0.90, None);
        assert_eq!(clean_dir.clearance_gate, ClearanceGate::Unrestricted);
        assert_eq!(
            clean_dir.dominant_churn_signature,
            ChurnSignature::LeafRefinement
        );
        locks2.sync_with_directive(&clean_dir, &graph).unwrap();
        assert!(!is_file_readonly(&impl_file).unwrap());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn reject_path_traversal_outside_workspace() {
        let ws = temp_workspace("traversal");
        let mut locks = WorkspaceLockManager::new(ws.clone());
        assert!(locks.lock_implementation_file("../escape.rs").is_err());
        let _ = fs::remove_dir_all(&ws);
    }
}
