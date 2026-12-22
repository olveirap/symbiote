//! Realistic session replay benchmark suite (`session_benchmarks`).
//! Prints a Markdown scorecard verifying Symbiote's epistemic metric claims
//! against hand-curated session traces in `benches/fixtures/sessions/`.

#[path = "session_replay_common.rs"]
mod session_replay_common;

use std::path::Path;

fn main() {
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("benches")
        .join("fixtures")
        .join("sessions");
    let scores = session_replay_common::run_all_sessions(&fixtures_dir);
    println!("{}", session_replay_common::format_scorecard(&scores));
    let any_failed = scores.iter().any(|s| !s.passed);
    if any_failed {
        std::process::exit(1);
    }
}
