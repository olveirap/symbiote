//! Shared session replay harness used by both `tests/session_benchmarks.rs`
//! and `benches/session_benchmarks.rs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use mod_exocortex::{
    commit_graph_delta, ActionKind, ActionVerdict, ActorActionProposal, ClearanceGate,
    ExocortexConfig, ExocortexHost, WorkstationArenaDriver,
};
use serde_json::Value;
use symbiote_core::{
    ArenaScope, ArtifactNode, ArtifactRole, DomainId, GraphDelta, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, ThesisNode, VerificationNode, VerificationStatus,
};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SessionScore {
    pub session_id: String,
    pub description: String,
    pub final_gate: String,
    pub saw_gates: Vec<String>,
    pub any_gated: bool,
    pub initial_eta: f32,
    pub final_eta: f32,
    pub min_theta: f32,
    pub final_theta: f32,
    pub duration_us: u128,
    pub passed: bool,
    pub failures: Vec<String>,
}

fn gate_name(gate: &ClearanceGate) -> &'static str {
    match gate {
        ClearanceGate::Unrestricted => "Unrestricted",
        ClearanceGate::AdvisoryFriction => "AdvisoryFriction",
        ClearanceGate::RequireVerification { .. } => "RequireVerification",
        ClearanceGate::RequireTheoryReconciliation { .. } => "RequireTheoryReconciliation",
        ClearanceGate::ReadOnlyHalt => "ReadOnlyHalt",
        ClearanceGate::EmergencyHalt { .. } => "EmergencyHalt",
    }
}

pub fn load_fixture_paths(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read fixtures dir {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    paths.sort();
    paths
}

pub fn replay_fixture(path: &Path) -> SessionScore {
    let raw = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()));
    let fixture: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", path.display()));

    let session_id = fixture["session_id"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let description = fixture["description"].as_str().unwrap_or("").to_string();
    let arena_id = fixture["arena_id"].as_str().unwrap_or("bench_arena");
    let churn_threshold = fixture["churn_threshold"].as_f64().unwrap_or(20.0) as f32;

    let mut graph = IntentExecutionGraph::with_arena(
        arena_id,
        ArenaScope::Repository,
        Some(DomainId::Implementation),
        churn_threshold,
    );
    let mut host = ExocortexHost::new(
        ExocortexConfig {
            default_churn_budget: churn_threshold,
            ..ExocortexConfig::default()
        },
        WorkstationArenaDriver::in_memory(),
    );
    let mut ts: u64 = 1_760_000_000;
    let start = Instant::now();

    let mut saw_gates: Vec<String> = Vec::new();
    let mut any_gated = false;
    let mut min_theta = 1.0f32;
    let initial_eta = graph.mean_convergence_eta();
    let mut final_gate = ClearanceGate::Unrestricted;

    if let Some(events) = fixture["events"].as_array() {
        for ev in events {
            ts += 60;
            match ev["kind"].as_str().unwrap_or("") {
                "plan_upsert" => {
                    let intent_id = ev["intent_id"].as_str().unwrap_or("i1");
                    let intent_label = ev["intent_label"].as_str().unwrap_or("Task");
                    let scope_id = ev["scope_id"].as_str().unwrap_or("default_scope");
                    let thesis_id = ev["thesis_id"].as_str().unwrap_or("t1");
                    let thesis_statement = ev["thesis_statement"].as_str().unwrap_or("Invariant");
                    let artifact_id = ev["artifact_id"].as_str().unwrap_or("src/lib.rs");
                    let role = match ev["artifact_role"]
                        .as_str()
                        .unwrap_or("InternalImplementation")
                    {
                        "BoundaryContract" => ArtifactRole::BoundaryContract,
                        _ => ArtifactRole::InternalImplementation,
                    };
                    let verification_id = ev["verification_id"].as_str().unwrap_or("v1");
                    let verification_label = ev["verification_label"].as_str().unwrap_or("test");

                    commit_graph_delta(
                        &mut graph,
                        "bench",
                        ts,
                        GraphDelta {
                            upserted_intents: vec![IntentNode {
                                intent_id: intent_id.into(),
                                label: intent_label.into(),
                                domain_slot: DomainId::Implementation,
                                deadline_window_active: true,
                                lifecycle_state: IntentLifecycleState::StrictContract,
                                ..Default::default()
                            }],
                            upserted_theses: vec![ThesisNode {
                                thesis_id: thesis_id.into(),
                                scope_id: scope_id.into(),
                                statement: thesis_statement.into(),
                                linked_intent_ids: vec![intent_id.into()],
                                linked_artifact_ids: vec![artifact_id.into()],
                                crystallization_score: 0.85,
                                ..Default::default()
                            }],
                            upserted_artifacts: vec![ArtifactNode {
                                artifact_id: artifact_id.into(),
                                label: artifact_id.into(),
                                role,
                                linked_intent_ids: vec![intent_id.into()],
                                accumulated_churn: 0.0,
                                mean_convergence_eta: 0.85,
                                ..Default::default()
                            }],
                            upserted_verifications: vec![VerificationNode {
                                verification_id: verification_id.into(),
                                label: verification_label.into(),
                                linked_artifact_id: artifact_id.into(),
                                status: VerificationStatus::Untested,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                    )
                    .expect("plan_upsert delta failed");
                }
                "mutate" => {
                    let artifact_id = ev["artifact_id"].as_str().unwrap_or("src/lib.rs");
                    let magnitude = ev["magnitude"].as_f64().unwrap_or(5.0) as f32;
                    let intent_id = ev["intent_id"].as_str().unwrap_or("i1");

                    let (directive, _) = host
                        .tick_and_realize(ts, &graph, graph.mean_convergence_eta(), None)
                        .expect("tick_and_realize failed");
                    let gate_str = gate_name(&directive.clearance_gate).to_string();
                    if !saw_gates.contains(&gate_str) {
                        saw_gates.push(gate_str);
                    }
                    if directive.clearance_gate != ClearanceGate::Unrestricted {
                        any_gated = true;
                    }

                    let verdict = host.evaluate_for_driver(
                        "workstation_mcp",
                        &ActorActionProposal {
                            proposal_id: uuid::Uuid::new_v4(),
                            actor_id: intent_id.into(),
                            action_kind: ActionKind::MutateArtifact,
                            target_artifact_id: Some(artifact_id.into()),
                            target_verification_id: None,
                            estimated_magnitude: magnitude,
                        },
                        &directive,
                        &graph,
                    );
                    if matches!(verdict, ActionVerdict::Denied { .. }) {
                        any_gated = true;
                    }

                    if let Some(art) = graph
                        .artifacts
                        .iter_mut()
                        .find(|a| a.artifact_id == artifact_id)
                    {
                        art.accumulated_churn += magnitude;
                        if !art.linked_intent_ids.contains(&intent_id.to_string()) {
                            art.linked_intent_ids.push(intent_id.to_string());
                        }
                    }
                }
                "record_verification" => {
                    let verification_id = ev["verification_id"].as_str().unwrap_or("v1");
                    let passed = ev["passed"].as_bool().unwrap_or(true);
                    if let Some(ver) = graph
                        .verifications
                        .iter_mut()
                        .find(|v| v.verification_id == verification_id)
                    {
                        let art_id = ver.linked_artifact_id.clone();
                        ver.status = if passed {
                            VerificationStatus::Passing
                        } else {
                            VerificationStatus::Failing
                        };
                        if let Some(art) =
                            graph.artifacts.iter_mut().find(|a| a.artifact_id == art_id)
                        {
                            if passed {
                                art.accumulated_churn = 0.0;
                                art.mean_convergence_eta =
                                    (art.mean_convergence_eta + 0.1).min(1.0);
                            } else {
                                art.mean_convergence_eta =
                                    (art.mean_convergence_eta - 0.2).max(0.0);
                            }
                        }
                    }
                }
                "contradict_thesis" => {
                    let thesis_id = ev["thesis_id"].as_str().unwrap_or("t1");
                    let count = ev["count"].as_u64().unwrap_or(1) as u32;
                    if let Some(thesis) = graph.theses.iter_mut().find(|t| t.thesis_id == thesis_id)
                    {
                        thesis.contradiction_count += count;
                        thesis.crystallization_score =
                            (thesis.crystallization_score - 0.2 * count as f32).max(0.05);
                    }
                }
                "reconcile_thesis" => {
                    let thesis_id = ev["thesis_id"].as_str().unwrap_or("t1");
                    let new_statement = ev["new_statement"].as_str().unwrap_or("Reconciled");
                    if let Some(thesis) = graph.theses.iter_mut().find(|t| t.thesis_id == thesis_id)
                    {
                        thesis.statement = new_statement.into();
                        thesis.contradiction_count = 0;
                        thesis.crystallization_score = 0.90;
                    }
                }
                other => panic!("unknown event kind '{other}' in {}", path.display()),
            }

            let (directive, _) = host
                .tick_and_realize(ts, &graph, graph.mean_convergence_eta(), None)
                .expect("tick_and_realize failed");
            final_gate = directive.clearance_gate;
            let gate_str = gate_name(&final_gate).to_string();
            if !saw_gates.contains(&gate_str) {
                saw_gates.push(gate_str);
            }
            if final_gate != ClearanceGate::Unrestricted {
                any_gated = true;
            }
            let cur_theta = graph.mean_crystallization_theta();
            if cur_theta < min_theta {
                min_theta = cur_theta;
            }
        }
    }

    let duration_us = start.elapsed().as_micros();
    let final_eta = graph.mean_convergence_eta();
    let final_theta = graph.mean_crystallization_theta();
    let final_gate_str = gate_name(&final_gate).to_string();

    // Evaluate claims
    let mut failures = Vec::new();
    let claims = &fixture["claims"];
    if let Some(expected) = claims["final_gate"].as_str() {
        if final_gate_str != expected {
            failures.push(format!(
                "expected final_gate={expected}, observed {final_gate_str}"
            ));
        }
    }
    if let Some(not_expected) = claims["final_gate_not"].as_str() {
        if final_gate_str == not_expected {
            failures.push(format!(
                "expected final_gate != {not_expected}, observed {final_gate_str}"
            ));
        }
    }
    if let Some(expected_any_gated) = claims["any_gated"].as_bool() {
        if any_gated != expected_any_gated {
            failures.push(format!(
                "expected any_gated={expected_any_gated}, observed {any_gated} (saw_gates={saw_gates:?})"
            ));
        }
    }
    if let Some(saw) = claims["saw_gate"].as_str() {
        if !saw_gates.iter().any(|g| g == saw) {
            failures.push(format!(
                "expected saw_gate to include '{saw}', observed {saw_gates:?}"
            ));
        }
    }
    if let Some(min_eta) = claims["min_final_eta"].as_f64() {
        if final_eta < min_eta as f32 {
            failures.push(format!(
                "expected final_eta >= {min_eta:.2}, observed {final_eta:.2}"
            ));
        }
    }
    if let Some(max_eta) = claims["max_final_eta"].as_f64() {
        if final_eta > max_eta as f32 {
            failures.push(format!(
                "expected final_eta <= {max_eta:.2}, observed {final_eta:.2}"
            ));
        }
    }
    if let Some(min_final_theta) = claims["min_final_theta"].as_f64() {
        if final_theta < min_final_theta as f32 {
            failures.push(format!(
                "expected final_theta >= {min_final_theta:.2}, observed {final_theta:.2}"
            ));
        }
    }
    if claims["theta_recovered"].as_bool() == Some(true) && final_theta <= min_theta {
        failures.push(format!(
            "expected final_theta ({final_theta:.2}) > min_theta ({min_theta:.2})"
        ));
    }

    SessionScore {
        session_id,
        description,
        final_gate: final_gate_str,
        saw_gates,
        any_gated,
        initial_eta,
        final_eta,
        min_theta,
        final_theta,
        duration_us,
        passed: failures.is_empty(),
        failures,
    }
}

pub fn run_all_sessions(dir: &Path) -> Vec<SessionScore> {
    load_fixture_paths(dir)
        .into_iter()
        .map(|p| replay_fixture(&p))
        .collect()
}

pub fn format_scorecard(scores: &[SessionScore]) -> String {
    let passed = scores.iter().filter(|s| s.passed).count();
    let total = scores.len();
    let mut lines = Vec::new();
    lines.push(format!(
        "## Session Benchmark Scorecard ({passed}/{total} passed)\n"
    ));
    lines.push("| Session | Final Gate | Any Gated | Final eta | Min/Final Theta | Duration (us) | Status |".to_string());
    lines.push("| :--- | :--- | :---: | :---: | :---: | :---: | :---: |".to_string());
    for s in scores {
        lines.push(format!(
            "| `{}` | `{}` | {} | {:.2} | {:.2} / {:.2} | {} | {} |",
            s.session_id,
            s.final_gate,
            if s.any_gated { "yes" } else { "no" },
            s.final_eta,
            s.min_theta,
            s.final_theta,
            s.duration_us,
            if s.passed { "PASS" } else { "FAIL" }
        ));
    }
    for s in scores.iter().filter(|s| !s.passed) {
        lines.push(format!("\n### FAIL: `{}`", s.session_id));
        for f in &s.failures {
            lines.push(format!("- {f}"));
        }
    }
    lines.join("\n")
}
