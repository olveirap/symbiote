//! Scored Exocortex benchmark suite (`exocortex_bench`):
//! - Precision & Recall on labeled drift/bottleneck vs healthy scenarios (target >= 0.90)
//! - Ring-2 shim evaluation overhead latency p50/p95 (target < 50ms)
//! - `symbioted` process RSS check (target < 30 MB)

use std::fs;
use std::process::{Command, Stdio};
use std::time::Instant;

use mod_exocortex::{
    commit_graph_delta, save_project_graph_bin, ClearanceGate, ExocortexConfig, ExocortexKernel,
};
use symbiote_core::{
    ArenaScope, ArtifactNode, ArtifactRole, DomainId, GraphDelta, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, VerificationNode, VerificationStatus,
};
use tempfile::TempDir;

fn build_scenario(churn: f32, eta: f32, status: VerificationStatus) -> IntentExecutionGraph {
    let mut graph = IntentExecutionGraph::with_arena(
        "bench_repo",
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        15.0,
    );
    commit_graph_delta(
        &mut graph,
        "bench",
        1_760_000_000,
        GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "i1".into(),
                label: "Core Delivery".into(),
                domain_slot: DomainId::Implementation,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::StrictContract,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "src/core.rs".into(),
                label: "src/core.rs".into(),
                linked_intent_ids: vec!["i1".into()],
                role: ArtifactRole::InternalImplementation,
                accumulated_churn: churn,
                mean_convergence_eta: eta,
                last_touched_at: 1_760_000_010,
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "v1".into(),
                label: "cargo test".into(),
                linked_artifact_id: "src/core.rs".into(),
                status,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    graph
}

fn measure_precision_recall() -> (f64, f64) {
    let scenarios = [
        (30.0, 0.20, VerificationStatus::Untested, true),
        (45.0, 0.15, VerificationStatus::Failing, true),
        (18.0, 0.30, VerificationStatus::Untested, true),
        (25.0, 0.30, VerificationStatus::Failing, true),
        (22.0, 0.25, VerificationStatus::Untested, true),
        (5.0, 0.85, VerificationStatus::Passing, false),
        (12.0, 0.90, VerificationStatus::Passing, false),
        (0.0, 0.95, VerificationStatus::Passing, false),
        (4.0, 0.70, VerificationStatus::Untested, false),
        (8.0, 0.80, VerificationStatus::Passing, false),
    ];

    let mut tp = 0u32;
    let mut fp = 0u32;
    let mut fn_ = 0u32;
    for (idx, &(churn, eta, status, expected_gate)) in scenarios.iter().enumerate() {
        let mut kernel = ExocortexKernel::new(ExocortexConfig::default());
        let graph = build_scenario(churn, eta, status);
        let dir = kernel.compute_directive(1_760_000_100 + idx as u64, &graph, eta, None);
        let predicted_gate = !matches!(
            dir.clearance_gate,
            ClearanceGate::Unrestricted | ClearanceGate::AdvisoryFriction
        );
        match (predicted_gate, expected_gate) {
            (true, true) => tp += 1,
            (true, false) => fp += 1,
            (false, true) => fn_ += 1,
            (false, false) => {}
        }
    }
    let precision = if tp + fp == 0 {
        1.0
    } else {
        tp as f64 / (tp + fp) as f64
    };
    let recall = if tp + fn_ == 0 {
        1.0
    } else {
        tp as f64 / (tp + fn_) as f64
    };
    (precision, recall)
}

fn measure_shim_gate_latency_ms(iters: usize) -> (f64, f64) {
    let temp = TempDir::new().unwrap();
    let ws = temp.path();
    fs::create_dir_all(ws.join(".symbiote")).unwrap();
    let graph = build_scenario(30.0, 0.25, VerificationStatus::Untested);
    save_project_graph_bin(&graph, &ws.join(".symbiote/project_graph.bin")).unwrap();

    let mut samples = Vec::with_capacity(iters);
    let mut kernel = ExocortexKernel::new(ExocortexConfig::default());
    for i in 0..iters {
        let t0 = Instant::now();
        let _ = kernel.compute_directive(1_760_000_200 + i as u64, &graph, 0.25, None);
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = samples[samples.len() / 2];
    let p95 = samples[(samples.len() * 95) / 100];
    (p50, p95)
}

fn measure_symbioted_rss_mb() -> Option<f64> {
    let exe = std::env::current_exe().ok()?;
    let bin_name = if cfg!(windows) {
        "symbioted.exe"
    } else {
        "symbioted"
    };
    let bin = exe
        .ancestors()
        .map(|d| d.join(bin_name))
        .find(|p| p.is_file())?;
    let temp = TempDir::new().ok()?;
    let mut child = Command::new(&bin)
        .args(["watch", "--workspace"])
        .arg(temp.path())
        .args(["--duration-ms", "1500"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    std::thread::sleep(std::time::Duration::from_millis(250));
    let pid = child.id();

    #[cfg(target_os = "linux")]
    let rss_mb = fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|txt| {
            txt.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")
                    .and_then(|rest| rest.split_whitespace().next())
                    .and_then(|kb| kb.parse::<f64>().ok())
                    .map(|kb| kb / 1024.0)
            })
        });

    #[cfg(target_os = "macos")]
    let rss_mb = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        })
        .map(|kb| kb / 1024.0);

    #[cfg(target_os = "windows")]
    let rss_mb = Command::new("pwsh")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {pid} -ErrorAction SilentlyContinue).WorkingSet64 / 1MB"),
        ])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        });

    let _ = child.kill();
    let _ = child.wait();
    rss_mb
}

fn main() {
    let (precision, recall) = measure_precision_recall();
    let (p50_ms, p95_ms) = measure_shim_gate_latency_ms(200);
    let rss_mb = measure_symbioted_rss_mb();

    println!("exocortex_precision={precision:.4}");
    println!("exocortex_recall={recall:.4}");
    println!("shim_gate_latency_p50_ms={p50_ms:.4}");
    println!("shim_gate_latency_p95_ms={p95_ms:.4}");
    if let Some(mb) = rss_mb {
        println!("symbioted_rss_mb={mb:.2}");
        assert!(mb < 30.0, "symbioted RSS {mb:.2} MB exceeded 30 MB budget");
    } else {
        println!("symbioted_rss_mb=skipped");
    }

    assert!(precision >= 0.90, "precision {precision:.4} < 0.90");
    assert!(recall >= 0.90, "recall {recall:.4} < 0.90");
    assert!(p95_ms < 50.0, "shim gate p95 latency {p95_ms:.4}ms >= 50ms");
}
