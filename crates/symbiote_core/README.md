# `symbiote_core`

Shared, zero-side-effect domain model, recursive 4-layer Intent Execution Graph (`IntentExecutionGraph`), continuity frame wire protocol, and boundary traits for Symbiote.

- **Specification**: [SPECS.md](../../SPECS.md)
- **Root Project Guide**: [README.md](../../README.md)

---

## Independent Usage

`symbiote_core` supports both `std` (default) and `no_std` environments (`#![cfg_attr(not(feature = "std"), no_std)]`). Its direct dependencies are `serde`, `uuid`, `zeroize`, and `ed25519-dalek` (`default-features = false`).

### Adding as a Cargo Dependency

```toml
# Default std build
symbiote_core = { path = "../symbiote_core" }

# Embedded / no_std check build
symbiote_core = { path = "../symbiote_core", default-features = false }
```

### Feature Flags

| Feature | Default | Implies | Purpose |
| :--- | :--- | :--- | :--- |
| `std` | Yes | `serde/std`, `uuid/std` | Enables standard library support. Disable with `--no-default-features` for `#![no_std]` targets. |

### Core Types & Entry Points

- **Telemetry**:
  - `TelemetrySignal` (`signal_id`, `source_id`, `event_type`, `timestamp`, `raw_magnitude`, `convergence_ratio`, `trust_tier`, `invariant_status`, `semantic_classification`)
  - `DomainId` (`Architecture`, `Implementation`, `Research`, `Verification`, `Delivery`, `Maintenance`, `Coordination`, `Recovery`, `Overdrive`)
  - `CanonicalActivityCategory` and `DisciplineTier`
- **Recursive 4-Layer Intent Execution Graph (`IntentExecutionGraph`)**:
  - `ArenaScope`: `Session` (L0) -> `Repository` (L1) -> `Project` (L2) -> `WorkEnvironment` (L3)
  - `IntentExecutionGraph::new(churn_threshold)` and `IntentExecutionGraph::with_arena(arena_id, arena_scope, domain_category, churn_threshold).with_parent(parent_arena_id)`
  - `ArenaTrajectorySummary`, `distill_summary(&self) -> ArenaTrajectorySummary`, `ingest_summary(&mut self, summary: &ArenaTrajectorySummary)`
  - `ProjectScopeNode`, `ThesisNode` (Theory Crystallization $\Theta$), `ArtifactRole` (`BoundaryContract` vs. `InternalImplementation`), `SessionTrajectoryDelta`, `ChurnSignature` (`LeafRefinement`, `OscillatingConflict`, `BoundaryShockwave`, `BlindDrift`)
  - `realize(&mut self, delta: &GraphDelta)`, `record_session_delta(&mut self, delta)`, `reconcile_thesis(&mut self, thesis_id, updated_statement, now_utc)`
  - `slice_bottleneck(&self) -> Option<BottleneckSlice>`, `mean_convergence_eta(&self)`, `mean_crystallization_theta(&self)`, `dominant_churn_signature(&self)`, `compute_state_hash(&self)`
- **Session Continuity Protocol (`continuity.rs`)**:
  - `TrajectoryContinuityFrame` (`#[repr(C)]`, exact 96-byte zero-string wire layout: 32-byte header/Q16 vector + 64-byte Ed25519 signature)
  - `ContinuityFrameKind` (`LeaseCheckout`, `LeaseCheckin`, `StatelessPulse`), `PairedTerminalKey`, `LeaseCustodyState`, `ContinuityError`
  - `q16_encode`, `q16_decode`, `crc32_ieee`, `terminal_id_short`, `register_paired_key_entry`, `build_signed_checkout_frame`, `record_stateless_pulse`, `validate_continuity_inbound`, `synthesize_telemetry_signal_from_frame`

### Architectural Invariants

1. **Pure Shared Contract**: `symbiote_core` contains no filesystem I/O, networking, UI, or module-specific orchestration logic.
2. **`no_std` Compatible Core**: Core data models, slot limits, and continuity wire encoding compile cleanly without `std` (`--no-default-features`).
3. **Recursive Uniformity**: Every tier (`Session`, `Repository`, `Project`, `WorkEnvironment`) is represented by the same `IntentExecutionGraph` contract and connects through `distill_summary()` / `ingest_summary()`.

---

## Independent Development & Testing

```powershell
# Verify no_std compilation
cargo check -p symbiote_core --no-default-features

# Verify strict compiler warnings with default std features
$env:RUSTFLAGS = "-D warnings"
cargo check -p symbiote_core --all-targets

# Run static analysis (Clippy)
cargo clippy -p symbiote_core --all-targets -- -D warnings

# Run unit tests
cargo test -p symbiote_core
```
