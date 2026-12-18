#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

export CARGO_TERM_COLOR="always"
export RUSTFLAGS="-D warnings"

echo "==> Format check (cargo fmt --all -- --check)"
cargo fmt --all -- --check

echo "==> Check symbiote_core (--no-default-features / no_std)"
cargo check -p symbiote_core --no-default-features

echo "==> Clippy lint check (cargo clippy --workspace --all-targets)"
cargo clippy --workspace --all-targets

echo "==> Run full workspace test suite (cargo test --workspace)"
cargo test --workspace

echo "==> Run E2E governance user stories (cargo test --test e2e_work_stories)"
cargo test --test e2e_work_stories

echo "All Symbiote local verification checks passed."
