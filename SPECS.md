# Symbiote Technical Specification

Symbiote is a local-first, recursive epistemic governance engine and harness bridge for AI coding agents. It anchors intent execution plans, measures trajectory convergence ($\eta$) and invariant crystallization ($\Theta$), prevents unverified thrashing loops, and federates engineering consensus across hierarchical workspaces without exposing internal leaf artifacts above the repository tier.

---

## 1. Crate Architecture

| Crate | Purpose | Execution Profile |
| :--- | :--- | :--- |
| `symbiote_core` | Core `IntentExecutionGraph` ($C$), epistemic metrics ($\eta$, $\Theta$), 4-layer `ArenaScope` distillation, churn signatures (`LeafRefinement`, `BlindDrift`, `OscillatingConflict`, `BoundaryShockwave`), Ed25519 telemetry wire codecs. | `#![no_std]` + `alloc` (optional `std`) |
| `symbiote_semantic_provider` | Normalization and bounded feature projection (`NormalizedSemanticFrame`, `SemanticProvider` trait, `DeterministicOverrideProvider`). Zero network calls. | `std` |
| `mod_sensory_ingest` | Zero-text source-trust telemetry verifier (`IpcIngestServer`), Ed25519 signature verification, replay/rate-limit checks, extractors, and plugin registry. | `std` |
| `mod_exocortex` | Layer 6A Governance Kernel (`ExocortexKernel`, `ClearanceGate`, `PacingEnvelope`), Layer 6B arena drivers (`WorkstationArenaDriver`, `CommsCloudArenaDriver`, `EmbodiedHardwareArenaDriver`), binary persistence (`.symbiote/project_graph.bin`), and recursive `FederatedConsensusEngine`. | `std` |
| `symbioted` | Headless daemon binary providing `init`, `inspect`, `mcp-stdio` (JSON-RPC 2.0), and harness `hook` commands (`session-start`, `pre-invocation`, `pre-tool-use`, `post-tool-use`). | `std` |

---

## 2. Recursive 4-Layer Hierarchy (`ArenaScope`)

Symbiote is recursive by design across four first-class layers linked by `parent_arena_id`:

| Level | `ArenaScope` | Canonical Disk Location | Tracked Dimensions & Distillation Rules |
| :--- | :--- | :--- | :--- |
| **L0** | `Session` | `<repo>/.symbiote/sessions/<id>.bin` | Intents, local file artifacts (`InternalImplementation` & `BoundaryContract`), unit verifications, per-turn churn, convergence $\eta$, theses. Distills complete artifacts & verifications up to `Repository`. |
| **L1** | `Repository` | `<repo>/.symbiote/project_graph.bin` | Repo intents, component `ProjectScopeNode` dependencies, theses ($\Theta$), shared boundary contracts, leaf artifacts, verifications, `ActiveCrucible` bottlenecks. Strips `InternalImplementation` filenames when distilling up to `Project`. |
| **L2** | `Project` | `<project>/.symbiote/project_graph.bin` | Multi-repo alignment, shared `BoundaryContract` schemas, rolled-up proxy nodes (`arena:<repo_id>`), project theses ($\Theta$), cross-repo `BoundaryShockwave` warnings. Strips leaf details before rolling up to `WorkEnvironment`. |
| **L3** | `WorkEnvironment` | `<env>/.symbiote/project_graph.bin` | Cross-project equilibrium (`contract:environment_equilibrium`), macro oscillation (`OscillatingConflict`), environment-level bottleneck slicing, overall $\eta$ & $\Theta$. Never stores raw source filenames from child repositories. |

Auto-discovery (`FederatedConsensusEngine::discover_hierarchy`) loads `.symbiote/sessions/*.bin`, the local `.symbiote/project_graph.bin`, and any ancestor `.symbiote/project_graph.bin` along parent directories, then runs bottom-up distillation in level order (`0 -> 1 -> 2 -> 3`).

---

## 3. Epistemic Metrics & Churn Signatures

- **Trajectory Convergence ($\eta \in [0.0, 1.0]$):** Weighted convergence of session mutations toward verified completion. Repeated unverified churn lowers $\eta$.
- **Theory Crystallization ($\Theta \in [0.0, 1.0]$):** Stability score across `ThesisNode` invariants. Verified leaf work raises $\Theta$; broken contracts or unverified boundary edits reduce $\Theta$ and increment contradiction counters.
- **Bottleneck Signatures (`ChurnSignature`):**
  - `LeafRefinement`: Expected implementation iteration within budget.
  - `BlindDrift`: Unverified churn exceeding `churn_threshold` without running linked checks or anchoring to a thesis.
  - `OscillatingConflict`: $A \to B \to A$ alternating intents on the same artifact accompanied by verification flips or boundary edits (common signal for user/spec thrashing).
  - `BoundaryShockwave`: A `BoundaryContract` mutation breaking two or more downstream dependent scopes/repositories.

---

## 4. Clearance Gates & Pre-Execution Interposition

`ExocortexKernel::compute_directive` maps graph metrics and bottlenecks to deterministic `ClearanceGate` states:

1. `Unrestricted`: Normal operation within churn and $\eta$ bounds.
2. `AdvisoryFriction`: High strain or divergent posture; mutations succeed with `AllowedWithFriction` advisory context.
3. `RequireVerification`: Convergence $\eta < \text{gate}$ or unverified churn exceeded budget; mutating code returns `Denied` while running blocking tests/checks (`ActionKind::ExecuteVerification` / escape hatch) remains allowed.
4. `RequireTheoryReconciliation`: `OscillatingConflict` or `BoundaryShockwave` active; mutating code is blocked until the thesis is reconciled (`ActionKind::UpdateThesisContract` / `symbiote_reconcile_thesis`).
5. `ReadOnlySanctuary` / `EmergencyHalt`: Read-only protective locks for critical fault states.

---

## 5. Binary Integrity & Harness Contracts

### Binary Storage (`.symbiote/project_graph.bin`)

```
[ 5 bytes: "SYMG\x01" ] [ 4 bytes: big-endian CRC32(payload) ] [ UTF-8 JSON IntentExecutionGraph ]
```

- Atomic write via temporary `.bin.tmp` + `rename`.
- Hard cap: `MAX_PROJECT_GRAPH_BIN_BYTES` = 16 MiB.
- Any CRC32 mismatch or invalid magic header fails safely instead of loading corrupted state.

### MCP Tools (`symbioted mcp-stdio`)

1. `symbiote_get_active_lens` — Reads current active intents, bottlenecks, $\eta$, $\Theta$, and federated alignment summary.
2. `symbiote_plan_upsert` — Upserts `scopes`, `intents`, `theses`, `artifacts`, and `verifications` into Graph $C$ and persists `.symbiote/project_graph.bin` + `.symbiote/active_lens.md`.
3. `symbiote_check_mutation` — Evaluates `ActorActionProposal` against the live kernel directive before modifying code.
4. `symbiote_record_verification` — Updates verification status (`Passing`/`Failing`), resets clean leaf churn on pass, and queues objective proof telemetry.
5. `symbiote_get_component_theory` — Returns component theses, $\Theta$, bottlenecks, and downstream drift warnings for a scope.
6. `symbiote_record_session_delta` — Appends a `SessionTrajectoryDelta` (`boundary_churn`, `leaf_churn`, `verification_outcome`, `session_eta`).
7. `symbiote_reconcile_thesis` — Resolves an oscillating or boundary conflict by recording the agreed invariant statement and incrementing $\Theta$.
8. `symbiote_get_federated_alignment` — Returns multi-layer `FederatedAlignmentReport` across mounted Session/Repository/Project/WorkEnvironment arenas.

### Harness Hook Contract (`symbioted hook <event>`)

- **`session-start`** -> `{"systemMessage": "[Symbiote] ..."}`
- **`pre-invocation`** -> `{"systemMessage": "..."}` on `invocationNum == 0` or active strain/bottleneck; `{}` otherwise.
- **`pre-tool-use`** -> `{"decision": "allow"}`, `{"decision": "allow", "systemMessage": "..."}`, or `{"decision": "deny", "reason": "...", "systemMessage": "..."}`.
- **`post-tool-use`** -> Updates `.symbiote/project_graph.bin` + `.symbiote/active_lens.md` and returns `{}`.

### Cross-Platform File Locks & Multi-Agent Artifact Leases

- Under gated states (`RequireVerification`, `RequireTheoryReconciliation`, `ReadOnlySanctuary`, `EmergencyHalt`), `WorkspaceLockManager` locks non-test implementation files read-only (`0o444` on Unix, `FILE_ATTRIBUTE_READONLY` on Windows) while keeping test files writable, and records locked paths atomically in `.symbiote/active_locks.json`.
- Upon returning to `Unrestricted` / `AdvisoryFriction` or running `symbioted recover-locks` (`recover_or_release_all_locks`), write permissions are cleanly restored.
- `WorkstationArenaDriver` also supports TTL-bounded `ArtifactLease` locks keyed by virtual UTC timestamps to prevent two concurrent subagents from mutating the same `ArtifactNode`.
