# `symbiote_semantic_provider`

Adaptive semantic runtime abstraction supporting constrained-RAM heuristic fallbacks, ephemeral local HTTP workers, resident model daemons, deterministic trigram embeddings, and deterministic test overrides.

- **Specification**: [SPECS.md](../../SPECS.md)
- **Root Project Guide**: [README.md](../../README.md)

---

## Independent Usage

`symbiote_semantic_provider` is a standalone workspace crate whose only runtime dependencies are `serde` and `serde_json` (no dependency on `symbiote_core` or sibling `mod_*` crates).

### Adding as a Cargo Dependency

```toml
symbiote_semantic_provider = { path = "../symbiote_semantic_provider" }
```

### Runtime Profiles & Constructors

`AdaptiveSemanticProvider` adapts inference execution to host memory and connectivity constraints via `SemanticRuntimeProfile`:

| Profile Variant | Constructor | Typical Use Case |
| :--- | :--- | :--- |
| `SemanticRuntimeProfile::HeuristicOnly` | `AdaptiveSemanticProvider::heuristic_only(...)` | Constrained-RAM / offline fallback within `CONSTRAINED_IDLE_RAM_CAP_BYTES` (30 MiB) |
| `SemanticRuntimeProfile::EphemeralWorker` | `AdaptiveSemanticProvider::ephemeral_worker(...)` / `AdaptiveSemanticProvider::ephemeral_worker_with_client(...)` | On-demand local inference endpoint (defaults to `DEFAULT_LOCAL_ENDPOINT_URI`: `http://127.0.0.1:11434/api/generate`) |
| `SemanticRuntimeProfile::ResidentDaemon` | `AdaptiveSemanticProvider::resident_daemon(...)` | Persistent `ResidentModelBackend` for low-latency structured extraction |

Memory footprint can be queried with `AdaptiveSemanticProvider::idle_ram_bytes`.

### Core API & Capabilities

- **Structured Extraction**: `extract_structured_typed` using `SemanticCapability` and `JsonSchema` definitions.
- **Endpoint Client Abstraction**: `EphemeralEndpointClient` trait and `HttpEndpointClient` implementation.
- **Deterministic Offline Embeddings**:
  - `EMBEDDING_DIM = 384`
  - `LatentProjectionSidecar::score_alignment(&str) -> [f32; 384]`
  - `SemanticCapability::score_alignment(...)`
- **Deterministic Override Testing**:
  - `DeterministicOverrideProvider` with `OverrideProviderMode` and `ManualExtractionOverride` for deterministic manual/live debugging without mutating production callers.

### Architectural Invariants

1. **Zero Workspace Coupling**: Does not depend on any sibling workspace crate (`symbiote_core` or `mod_*`), keeping semantic inference pluggable and independently testable.
2. **Bounded Fallback Footprint**: `CONSTRAINED_IDLE_RAM_CAP_BYTES` is capped at `30 * 1024 * 1024` bytes (30 MiB) for constrained heuristic operation.
3. **Deterministic Embeddings**: `LatentProjectionSidecar::score_alignment` produces reproducible 384-dimensional vectors without external model weights.

---

## Independent Development & Testing

```powershell
# Check with strict warnings
$env:RUSTFLAGS = "-D warnings"
cargo check -p symbiote_semantic_provider --all-targets

# Static analysis
cargo clippy -p symbiote_semantic_provider --all-targets -- -D warnings

# Run crate unit tests
cargo test -p symbiote_semantic_provider
```
