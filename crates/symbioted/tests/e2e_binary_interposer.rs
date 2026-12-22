//! Black-box compiled-binary E2E tests for `symbioted` 3-ring `EnvInterposer`:
//! 1. Temp `git` repo + real `$PATH` shim veto (`[EXOCORTEX GATE]` on `stderr`, exit 73)
//!    + Ring-3 read-only lock (`src/lib.rs` read-only, `tests/unit_test.rs` writable)
//!    + auto-unlock on passing test command exit 0 -> subsequent `git commit` succeeds.
//! 2. Real child `symbioted watch` process holding Ring-3 lock & `.symbiote/permission_lease.json`
//!    abruptly killed via `Child::kill()` (`SIGKILL` / `TerminateProcess`), recovered via
//!    `symbioted recover-locks`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use mod_exocortex::{
    commit_graph_delta, is_file_readonly, save_project_graph_bin, EXOCORTEX_GATE_PREFIX,
    PERMISSION_LEASE_REL_PATH, SHIM_VETO_EXIT_CODE,
};
use symbiote_core::{
    ArenaScope, ArtifactNode, ArtifactRole, DomainId, GraphDelta, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, VerificationNode, VerificationStatus,
};
use tempfile::TempDir;

fn symbioted_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_symbioted"))
}

fn preferred_path_env(prefix_dirs: &[&Path]) -> std::ffi::OsString {
    let mut entries: Vec<PathBuf> = prefix_dirs.iter().map(|p| p.to_path_buf()).collect();
    #[cfg(windows)]
    {
        let native_git = PathBuf::from(r"C:\Program Files\Git\cmd");
        if native_git.is_dir() {
            entries.push(native_git);
        }
    }
    if let Some(existing) = env::var_os("PATH") {
        for p in env::split_paths(&existing) {
            #[cfg(windows)]
            if p.to_string_lossy()
                .to_ascii_lowercase()
                .contains(r"scoop\shims")
            {
                continue;
            }
            entries.push(p);
        }
    }
    env::join_paths(entries).expect("join PATH entries")
}

fn real_git_command() -> Command {
    #[cfg(windows)]
    {
        let native_git = PathBuf::from(r"C:\Program Files\Git\cmd\git.exe");
        if native_git.is_file() {
            return Command::new(native_git);
        }
    }
    Command::new("git")
}

fn seed_bottlenecked_workspace(ws: &Path) {
    fs::create_dir_all(ws.join("src")).unwrap();
    fs::create_dir_all(ws.join("tests")).unwrap();
    fs::write(ws.join("src/lib.rs"), "pub fn answer() -> u32 { 42 }\n").unwrap();
    fs::write(
        ws.join("tests/unit_test.rs"),
        "#[test] fn ok() { assert_eq!(1, 1); }\n",
    )
    .unwrap();

    let init_out = Command::new(symbioted_bin())
        .args(["init", "--workspace"])
        .arg(ws)
        .args(["--scope", "repository", "--churn-threshold", "10"])
        .output()
        .expect("run symbioted init");
    assert!(init_out.status.success(), "init failed: {init_out:?}");

    let mut graph = IntentExecutionGraph::with_arena(
        "repo_e2e_binary",
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        10.0,
    );
    commit_graph_delta(
        &mut graph,
        "e2e_seed",
        1_760_000_000,
        GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "i_e2e".into(),
                label: "Stabilize E2E".into(),
                domain_slot: DomainId::Implementation,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "src/lib.rs".into(),
                label: "src/lib.rs".into(),
                linked_intent_ids: vec!["i_e2e".into()],
                role: ArtifactRole::InternalImplementation,
                accumulated_churn: 30.0,
                mean_convergence_eta: 0.25,
                last_touched_at: 1_760_000_100,
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver_e2e".into(),
                label: "unit_test".into(),
                linked_artifact_id: "src/lib.rs".into(),
                status: VerificationStatus::Untested,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .expect("commit graph delta");
    save_project_graph_bin(&graph, &ws.join(".symbiote/project_graph.bin")).unwrap();
}

fn create_passing_test_binary(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    #[cfg(windows)]
    {
        fs::write(
            dir.join("symbiote-test-pass.cmd"),
            "@echo off\r\nexit /b 0\r\n",
        )
        .unwrap();
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("symbiote-test-pass");
        fs::write(&path, "#!/usr/bin/env sh\nexit 0\n").unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
    }
}

#[test]
fn e2e_path_shim_vetoes_git_commit_locks_source_and_unlocks_on_passing_test() {
    let temp = TempDir::new().unwrap();
    let ws = temp.path().join("repo");
    let shim_dir = temp.path().join("shims");
    let real_bin_dir = temp.path().join("real_bin");
    fs::create_dir_all(&ws).unwrap();
    create_passing_test_binary(&real_bin_dir);

    seed_bottlenecked_workspace(&ws);

    // Initialize a real git repository
    assert!(real_git_command()
        .arg("init")
        .current_dir(&ws)
        .status()
        .unwrap()
        .success());
    assert!(real_git_command()
        .args(["config", "user.email", "ci@symbiote.local"])
        .current_dir(&ws)
        .status()
        .unwrap()
        .success());
    assert!(real_git_command()
        .args(["config", "user.name", "Symbiote CI"])
        .current_dir(&ws)
        .status()
        .unwrap()
        .success());
    assert!(real_git_command()
        .args(["add", "."])
        .current_dir(&ws)
        .status()
        .unwrap()
        .success());
    assert!(real_git_command()
        .args(["commit", "-m", "initial"])
        .current_dir(&ws)
        .status()
        .unwrap()
        .success());

    // Install Ring-2 $PATH shims for git and our passing test runner
    let install_out = Command::new(symbioted_bin())
        .args(["install-shims", "--workspace"])
        .arg(&ws)
        .args(["--shim-dir"])
        .arg(&shim_dir)
        .args(["--commands", "git,symbiote-test-pass"])
        .output()
        .expect("install shims");
    assert!(
        install_out.status.success(),
        "install-shims failed: {install_out:?}"
    );

    // Trigger inspect via real binary so Ring-3 locks src/lib.rs read-only while tests/unit_test.rs stays writable
    let inspect_out = Command::new(symbioted_bin())
        .args(["inspect", "--workspace"])
        .arg(&ws)
        .output()
        .expect("run inspect");
    assert!(inspect_out.status.success());
    assert!(
        is_file_readonly(&ws.join("src/lib.rs")).unwrap(),
        "src/lib.rs must be locked read-only"
    );
    assert!(
        !is_file_readonly(&ws.join("tests/unit_test.rs")).unwrap(),
        "tests/unit_test.rs must remain writable"
    );
    assert!(
        ws.join(PERMISSION_LEASE_REL_PATH).is_file(),
        "permission_lease.json must exist"
    );

    let shimmed_path = preferred_path_env(&[&shim_dir, &real_bin_dir]);

    // 1. Attempt git commit through Ring-2 $PATH shim -> VETOED (exit 73 + [EXOCORTEX GATE] on stderr)
    #[cfg(windows)]
    let veto_out = Command::new("cmd")
        .args(["/C", "git", "commit", "--allow-empty", "-m", "blocked"])
        .current_dir(&ws)
        .env("PATH", &shimmed_path)
        .output()
        .expect("run shimmed git commit");
    #[cfg(not(windows))]
    let veto_out = Command::new("git")
        .args(["commit", "--allow-empty", "-m", "blocked"])
        .current_dir(&ws)
        .env("PATH", &shimmed_path)
        .output()
        .expect("run shimmed git commit");

    assert_eq!(veto_out.status.code(), Some(SHIM_VETO_EXIT_CODE));
    let stderr_str = String::from_utf8_lossy(&veto_out.stderr);
    assert!(
        stderr_str.contains(EXOCORTEX_GATE_PREFIX),
        "expected {EXOCORTEX_GATE_PREFIX} in stderr, got: {stderr_str}"
    );

    // 2. Execute passing test runner through Ring-2 shim -> auto-unlocks src/lib.rs
    #[cfg(windows)]
    let pass_out = Command::new("cmd")
        .args(["/C", "symbiote-test-pass"])
        .current_dir(&ws)
        .env("PATH", &shimmed_path)
        .output()
        .expect("run shimmed passing test");
    #[cfg(not(windows))]
    let pass_out = Command::new("symbiote-test-pass")
        .current_dir(&ws)
        .env("PATH", &shimmed_path)
        .output()
        .expect("run shimmed passing test");

    assert!(
        pass_out.status.success(),
        "passing test shim failed: {pass_out:?}"
    );
    assert!(
        !is_file_readonly(&ws.join("src/lib.rs")).unwrap(),
        "src/lib.rs must auto-unlock on test exit 0"
    );
    assert!(
        !ws.join(PERMISSION_LEASE_REL_PATH).exists(),
        "permission_lease.json must be removed after unlock"
    );

    // 3. Subsequent git commit through shim now succeeds (exit 0)
    #[cfg(windows)]
    let commit_out = Command::new("cmd")
        .args(["/C", "git", "commit", "--allow-empty", "-m", "unblocked"])
        .current_dir(&ws)
        .env("PATH", &shimmed_path)
        .output()
        .expect("run unblocked git commit");
    #[cfg(not(windows))]
    let commit_out = Command::new("git")
        .args(["commit", "--allow-empty", "-m", "unblocked"])
        .current_dir(&ws)
        .env("PATH", &shimmed_path)
        .output()
        .expect("run unblocked git commit");

    assert!(
        commit_out.status.success(),
        "expected git commit to succeed after passing test: {commit_out:?}"
    );
}

#[test]
fn e2e_watch_sigkill_crash_recovery_restores_writable_files() {
    let temp = TempDir::new().unwrap();
    let ws = temp.path().join("crash_repo");
    fs::create_dir_all(&ws).unwrap();
    seed_bottlenecked_workspace(&ws);

    let mut child = Command::new(symbioted_bin())
        .args(["watch", "--workspace"])
        .arg(&ws)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn symbioted watch");

    let lease_path = ws.join(PERMISSION_LEASE_REL_PATH);
    let target_file = ws.join("src/lib.rs");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if lease_path.is_file() && is_file_readonly(&target_file).unwrap_or(false) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(
        lease_path.is_file(),
        "watch must create permission_lease.json"
    );
    assert!(
        is_file_readonly(&target_file).unwrap(),
        "watch must lock src/lib.rs read-only"
    );

    // Abruptly terminate child (SIGKILL on Unix, TerminateProcess on Windows)
    child.kill().expect("kill child watch process");
    let _ = child.wait().expect("reap killed child");

    // Lease and read-only lock must still be present on disk after crash
    assert!(
        lease_path.is_file(),
        "permission_lease.json must survive abrupt crash"
    );
    assert!(
        is_file_readonly(&target_file).unwrap(),
        "src/lib.rs remains read-only before recovery"
    );

    // Recover locks via real compiled binary
    let rec_out = Command::new(symbioted_bin())
        .args(["recover-locks", "--workspace"])
        .arg(&ws)
        .output()
        .expect("run recover-locks");
    assert!(
        rec_out.status.success(),
        "recover-locks failed: {rec_out:?}"
    );
    assert!(
        !is_file_readonly(&target_file).unwrap(),
        "src/lib.rs must be writable after recover-locks"
    );
    assert!(
        !lease_path.exists(),
        "permission_lease.json must be deleted after recover-locks"
    );
}
