# `mod_exocortex`

**Mod-06 (Abstract Exocortex Manifold & Arena Governance)**: Efferent action-perception manifold translating Graph $C$ invariants (`IntentExecutionGraph`) and optional read-only telemetry (`SymbioteLeaseView`) into pre-execution gates, pacing envelopes, recursive multi-layer consensus, and arena drivers.

- **Specification**: [SPECS.md](../../SPECS.md)
- **Root Project Guide**: [README.md](../../README.md)

---

## Independent Usage

`mod_exocortex` runs either **Standalone** (`symbiote_view = None`) or **Symbiotic Paired** (over a read-only `SymbioteLeaseView` + `Mod-01` `IngestEnvelope` bridge). It depends only on `symbiote_core`, `mod_sensory_ingest`, `serde`, `serde_json`, `uuid`, `ed25519-dalek`, `crc32fast`, `png`, and `qrcode`.

### Adding as a Cargo Dependency

```toml
mod_exocortex = { path = "../mod_exocortex" }
```

### Submodules & Public API

- **`kernel` (Layer 6A Governance Core)**:
  - `ExocortexKernel`: `compute_directive(now_utc, graph, recent_eta, symbiote_view)`, `evaluate_proposal(proposal, directive, graph)`, `trigger_emergency_halt(reason)`, `clear_emergency_halt()`
  - `SymbioteLeaseView` (TTL + 5s forward-skew validated), `OperatingMode` (`StandaloneGraphOnly`, `SymbioticPaired`), `ClearanceGate` (`Unrestricted`, `AdvisoryFriction`, `RequireVerification`, `RequireTheoryReconciliation`, `ReadOnlySanctuary`, `EmergencyHalt`), `HaltReason`, `PacingEnvelope`, `ExocortexDirective`
  - `ActionKind` (`ReadContext`, `MutateArtifact`, `ExecuteVerification`, `UpdateThesisContract`, `ExternalDispatch`, `PhysicalActuation`), `ActorActionProposal`, `ActionVerdict`
- **`drivers` (Layer 6B Pluggable Arena Drivers)**:
  - `ExocortexDriver` trait (`realize_directive`, `on_actor_proposal`, `drain_ingest_envelopes`, `inspection_summary`)
  - `WorkstationArenaDriver`: atomic `.symbiote/active_lens.md` and `.symbiote/project_graph.bin` persistence, MCP resources (`symbiote://context/active_lens`, `symbiote://graph/bottleneck`, `symbiote://graph/theories`, `symbiote://graph/federation`), 8 MCP tools (`symbiote_get_active_lens`, `symbiote_plan_upsert`, `symbiote_get_component_theory`, `symbiote_get_federated_alignment`, `symbiote_check_mutation`, `symbiote_record_session_delta`, `symbiote_record_verification`, `symbiote_reconcile_thesis`), and JSON-RPC 2.0 handlers (`handle_json_rpc_message`, `handle_json_rpc`)
  - `CommsCloudArenaDriver`: inbound DND hold / outbound review gating, bounded `held_dispatches` (`MAX_HELD_DISPATCHES = 256`)
  - `EmbodiedHardwareArenaDriver`: `KinematicSafetyEnvelope` velocity/torque scaling, Sanctuary/3-heartbeat E-stop interlock, and `record_camera_verification()`
- **`federation` (Recursive 4-Layer Consensus & `.symbiote/project_graph.bin` Persistence)**:
  - `FederatedConsensusEngine`: `mount_arena`, `mount_session`, `mount_repository`, `mount_project`, `discover_hierarchy`, `synchronize_and_evaluate() -> FederatedAlignmentReport`, `rollup_into_environment_graph`
  - `CrossProjectDriftKind`, `CrossProjectDriftWarning`, `FederatedAlignmentReport`, `save_project_graph_bin`, `load_project_graph_bin`
- **`host` (Multiplexer & Inspector)**:
  - `ExocortexHost`: `federation: FederatedConsensusEngine`, `tick_and_realize(...)`, `evaluate_for_driver(...)`, `handle_workstation_mcp_mut(...)`, `drain_all_envelopes(...)`, `flush_to_mod01(...)`, `inspection_report() -> Option<ExocortexInspectionReport>`
- **`continuity_bridge` & `visual_codec`**:
  - `SessionContinuityBridge`: `checkout_lease`, `import_checkout_on_sandbox`, `export_checkin_from_sandbox`, `reconcile_checkin_on_host`, `emit_stateless_pulse`, `force_reclaim_lease`
  - `VisualContinuityCodec`: `to_uri` / `from_uri`, `render_terminal_qr` / `render_ansi_qr`, `encode_badge_png` / `decode_badge_png`

### Architectural Invariants

1. **Verification & Theory Escape Hatch**: `ReadContext`, `ExecuteVerification`, and `UpdateThesisContract` remain permitted under `RequireVerification`, `RequireTheoryReconciliation`, and `ReadOnlySanctuary` unless `EmergencyHalt` is active.
2. **Standalone Determinism & Ephemeral Projections**: Expired or future-skewed `SymbioteLeaseView` snapshots fall back seamlessly to `StandaloneGraphOnly`, and deleted `.symbiote/active_lens.md` projections regenerate on the next tick.

---

## Independent Development & Testing

```powershell
# Check and lint Mod-06 independently
$env:RUSTFLAGS = "-D warnings"
cargo check -p mod_exocortex --all-targets
cargo clippy -p mod_exocortex --all-targets -- -D warnings

# Run all unit tests + integration scenarios
cargo test -p mod_exocortex
cargo test -p mod_exocortex --test exocortex_scenarios
```
