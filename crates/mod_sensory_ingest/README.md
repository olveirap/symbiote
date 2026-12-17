# `mod_sensory_ingest`

**Mod-01 (Sensory Ingest)**: Privacy-preserving telemetry capture, burst-coalesced channels, idempotent queue reconciliation, cryptographic proof attachment verification, and modular discipline plugins.

- **Specification**: [SPECS.md](../../SPECS.md)
- **Root Project Guide**: [README.md](../../README.md)

---

## Independent Usage

`mod_sensory_ingest` depends only on `symbiote_core`, `symbiote_semantic_provider`, and standard serialization/hashing crates (`serde`, `serde_json`, `glob`, `uuid`, `sha2`).

### Adding as a Cargo Dependency

```toml
mod_sensory_ingest = { path = "../mod_sensory_ingest" }
```

### Submodules & Public API

- **`channels` (Ingress Channels & Deduplication)**:
  - `IngestionChannel` trait
  - `IdempotencyLruCache` (`IDEMPOTENCY_LRU_CAPACITY = 1000`)
  - `BurstCoalescer` (`BURST_COALESCING_WINDOW_SECS = 5`, `MAX_BODY_BYTES = 65_536`)
  - `FreeformNoteChannel` (`CHANNEL_ID = "freeform_note_channel"`): `in_memory()`, `watch_path(...)`, `push_note_batch(...)`, `drain_envelopes_at(...)`
  - `PassiveIpcChannel` (`CHANNEL_ID = "passive_ipc_channel"`) and `IpcIngestServer::listen`
  - `ProofAttachmentChannel` (`CHANNEL_ID = "proof_attachment_channel"`): `ProofDropManifest`, `stage_proof`, `stage_raw_bytes`
- **`extractors` (Semantic Reconciliation & Proof Verification)**:
  - `DEFAULT_PROOF_MAX_AGE_SECS = 7 * 86_400`
  - `DailyClaimLedger`
  - `NoteBatchReconciler::reconcile_freeform_note(envelope, daily_ledger, graph, provider) -> Result<NoteReconciliationReport, IngestError>`
  - `ProofVerifier::attach_proof(...)` and `ProofVerifier::attach_proof_at(...)` returning `Result<ProofVerificationResult, IngestError>`
- **`plugins` (Craft & Knowledge Discipline Plugins)**:
  - `DevCraftPlugin`
  - `GeneralKnowledgePlugin` (`ScholarCraftPlugin` type alias)
- **Root Helpers & Bounds**:
  - `into_telemetry_signal`, `build_passive_envelope`, `ArtifactFilter::sanitize_magnitude`
  - `VectorIndex`, `SemanticEnricher`, `HeuristicFallback`
  - Bounds: `MAX_DIFF_MAGNITUDE = 1000.0`, `MAX_TIMER_MINUTES = 240.0`, `HARD_INFERENCE_TIMEOUT_MS = 2500`, `MAX_EXCERPT_CHARS = 120`

### Architectural Invariants

1. **Craft-Agnostic Core**: Language/tool-specific parsing terms stay inside plugins and never leak into `symbiote_core` telemetry schemas.
2. **Privacy-Preserving Sanitization**: Magnitudes are clamped (`MAX_DIFF_MAGNITUDE`, `MAX_TIMER_MINUTES`) and freeform text excerpts remain capped (`MAX_EXCERPT_CHARS = 120`).

---

## Independent Development & Testing

```powershell
# Check and lint Mod-01 independently
$env:RUSTFLAGS = "-D warnings"
cargo check -p mod_sensory_ingest --all-targets
cargo clippy -p mod_sensory_ingest --all-targets -- -D warnings

# Run all unit tests
cargo test -p mod_sensory_ingest
```
