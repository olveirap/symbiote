#[path = "../benches/session_replay_common.rs"]
mod session_replay_common;

use std::path::Path;

#[test]
fn session_benchmark_fixtures_pass_all_metric_claims() {
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("benches")
        .join("fixtures")
        .join("sessions");
    let scores = session_replay_common::run_all_sessions(&fixtures_dir);
    assert!(
        scores.len() >= 5,
        "expected at least 5 session fixtures, found {}",
        scores.len()
    );
    let scorecard = session_replay_common::format_scorecard(&scores);
    println!("{scorecard}");
    let failed: Vec<_> = scores.iter().filter(|s| !s.passed).collect();
    assert!(
        failed.is_empty(),
        "session benchmark claim failures:\n{scorecard}"
    );
}
