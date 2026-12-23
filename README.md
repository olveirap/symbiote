# symbiote

Shared system memory that actually enforces itself.

When coding agents handle most of the implementation, it is easy for both the developer and the agents to lose track of how the system fits together. Static docs like wikis or `CLAUDE.md` files help, but they drift out of date and are easy to ignore once a session gets messy.

`symbiote` is a local daemon that maintains a live model of a workspace—its intents, component invariants, artifacts, and verifications—and checks that model against real execution. When changes start drifting from declared invariants, thrashing without test runs, or conflicting across features, it surfaces the issue and gates further edits at the harness boundary.

---

## What it does

- **Tracks the working model:** Maps declared intents and invariants against actual files and test results across sessions, repositories, projects, and work environments.
- **Classifies churn:** Separates normal local iteration (`LeafRefinement`) from cross-feature conflicts (`OscillatingConflict`), upstream contract breaks (`BoundaryShockwave`), and unverified edits (`BlindDrift`).
- **Enforces checks at the harness boundary:** Exposes live state via MCP (`symbioted mcp-stdio`) and projected context files (`.symbiote/active_lens.md`), and blocks blind edits via Pi and AGY CLI hooks (`PreToolUse`/`PostToolUse` and `tool_call`/`tool_result`) until blocking tests pass or conflicting invariants are reconciled.

---

## Recursive 4-Layer Architecture

```mermaid
flowchart TD
    L0["L0: Session (.symbiote/sessions/<id>.bin)<br/>Intents · Artifacts · Checks · Local Churn · eta · Theta"]
    L1["L1: Repository (.symbiote/project_graph.bin)<br/>Component Scopes · Theses · BoundaryContracts · Leaf Files · Verifications"]
    L2["L2: Project (<project>/.symbiote/project_graph.bin)<br/>Multi-Repo Consensus · Cross-Repo Drift · Proxy Repo Summaries"]
    L3["L3: MetaFederation (<env>/.symbiote/project_graph.bin)<br/>Portfolio Equilibrium · Macro Oscillation · Environment Bottleneck"]

    L0 -->|"Distills full artifacts & checks"| L1
    L1 -->|"Strips leaf paths; exports theses & contracts"| L2
    L2 -->|"Rolls up equilibrium & macro bottlenecks"| L3
```

Every tier uses the same `IntentExecutionGraph` schema—tracking `arena_scope`, `parent_arena_id`, `intents`, `scopes`, `theses` ($\Theta$), `artifacts` (`BoundaryContract` vs `InternalImplementation`), `verifications`, and `trajectory_history` ($\eta$)—while distilling upward so leaf implementation details stay scoped inside repositories:

| Layer | `ArenaScope` | Typical Parent | Detailed Leaf Files Kept? | What Rolls Up to Parent |
| :--- | :--- | :--- | :--- | :--- |
| **L0 — Session** | `session` | `Repository` | Yes | Active intents, touched artifacts, unit checks, local trajectories |
| **L1 — Repository** | `repository` | `Project` | Yes (locally only) | Repo thesis crystallization ($\Theta$), `BoundaryContract` nodes, bottleneck slice, redacted trajectories |
| **L2 — Project** | `project` | `MetaFederation` | **No** (redacted) | Cross-repo drift warnings (`BoundaryShockwave`), project-level strain & $\eta$ |
| **L3 — MetaFederation** | `work_environment` | `None` (Root) | **No** (redacted) | Shared equilibrium (`contract:environment_equilibrium`), cross-project oscillation, macro bottlenecks |

---

## Installation

### 1. Build & Install `symbioted`

Requires a stable Rust toolchain (`rustc` + `cargo`). See [docs/INSTALL_AND_RUN.md](./docs/INSTALL_AND_RUN.md) for full Windows (MSVC), Linux, and macOS prerequisites and local verification instructions (`.\scripts\verify_local.ps1` / `./scripts/verify_local.sh`).

```powershell
git clone https://github.com/olveirap/symbiote.git
Set-Location symbiote
cargo install --path crates/symbioted --locked
symbioted --version
```

*(Note: `symbioted` is the standalone daemon binary, renamed from `symbiote_workd`. Alternatively, build `cargo build --release` and add `target/release` to your `PATH`, or point `SYMBIOTE_BIN` to the compiled executable.)*

### 2. Install on Pi (`pi`)

This repository is a ready-to-install **Pi package** (`package.json` with `./extensions`, `./skills`, and `./prompts`):

```powershell
# Install directly from GitHub
pi install git:github.com/olveirap/symbiote

# Or install/link your local clone during development
pi install ./symbiote
```

What Pi gets automatically:
- **8 native tools** (`extensions/symbiote.ts`): `symbiote_get_active_lens`, `symbiote_plan_upsert`, `symbiote_check_mutation`, `symbiote_record_verification`, `symbiote_get_component_theory`, `symbiote_record_session_delta`, `symbiote_reconcile_thesis`, and `symbiote_get_federated_alignment`.
- **Execution guard hooks** (`tool_call` / `tool_result`): blocks thrashing mutations when `symbioted` enters `RequireVerification` or `RequireTheoryReconciliation` and records edit churn/test runs continuously.
- **Prompt & Skill**: `/symbiote` prompt (`prompts/symbiote.md`) and `skills/symbiote/SKILL.md`.

### 3. Install on AGY CLI (`agy`)

This repository is also a valid **AGY CLI plugin** (`plugin.json`, `mcp_config.json`, `hooks.json`, `rules/AGENTS.md`, `skills/symbiote/SKILL.md`).

Link or copy the repository into your project `.agents/` or user `~/.gemini/config/` customization root, or add it via the Plugins directory, then verify:

```powershell
# Option A: Project-local customization (drop plugin files into .agents/)
New-Item -ItemType Directory -Force .agents | Out-Null
Copy-Item -Recurse symbiote\rules, symbiote\skills .agents\
Copy-Item symbiote\mcp_config.json, symbiote\hooks.json .agents\

# Option B: Install as a plugin directory and enable with AGY CLI
agy plugin list
agy plugin enable symbiote
```

Initialize Symbiote inside your workspace (optional — `symbioted` also initializes lazily on first tool or hook invocation):

```powershell
symbioted init --workspace . --scope repository
symbioted seed --workspace . --source seed_timeline.json
symbioted inspect --workspace .
```

> **Git worktrees:** `symbioted` automatically resolves Git worktrees (via the `.git` file `gitdir:` / `commondir`) back to the parent repository's `.symbiote/` directory so there is one shared state per repo. For tools that read `.symbiote/active_lens.md` directly inside a worktree, link `<worktree>/.symbiote` to `<main_repo>/.symbiote` (e.g., `New-Item -ItemType Junction` on Windows or `ln -s` on Linux/macOS). Concurrent agents should write to isolated L0 session graphs (`.symbiote/sessions/<id>.bin`) and reconcile into the L1 repository graph when a session ends.

---

## Walkthrough Examples

### Example 1: Structured Planning Before Writing Code

Before editing files, the agent calls `symbiote_get_active_lens` and anchors the work plan with `symbiote_plan_upsert`:

```json
{
  "name": "symbiote_plan_upsert",
  "arguments": {
    "scopes": [
      { "scope_id": "auth_gateway", "upstream_contract_dependencies": [] }
    ],
    "intents": [
      {
        "intent_id": "intent_pkce_hardening",
        "label": "Enforce strict PKCE verifier checks on OAuth callbacks",
        "domain_slot": "Architecture"
      }
    ],
    "theses": [
      {
        "thesis_id": "thesis_pkce_verifier",
        "scope_id": "auth_gateway",
        "statement": "Every OAuth code exchange validates SHA-256 code_verifier before issuing tokens",
        "linked_intent_ids": ["intent_pkce_hardening"],
        "linked_artifact_ids": ["art_oauth_callback"]
      }
    ],
    "artifacts": [
      {
        "artifact_id": "art_oauth_callback",
        "label": "src/auth/callback.rs",
        "linked_intent_ids": ["intent_pkce_hardening"],
        "role": "BoundaryContract"
      }
    ],
    "verifications": [
      {
        "verification_id": "ver_pkce_suite",
        "label": "cargo test oauth_pkce",
        "linked_artifact_id": "art_oauth_callback"
      }
    ]
  }
}
```

Symbiote persists `.symbiote/project_graph.bin` (CRC32-checked) and renders `.symbiote/active_lens.md`, giving every subsequent turn a compact single-screen view of active intents, invariants ($\Theta$), and pending checks.

---

### Example 2: Reconciling User Drift or Oscillating Goals

Suppose across turns a user repeatedly switches direction — first optimizing `src/scheduler.rs` for low latency (`intent_low_latency`), then asking to minimize memory (`intent_min_mem`) while breaking verification, then pivoting back to low latency (`intent_low_latency`):

1. Symbiote detects the $A \to B \to A$ trajectory with verification flip / boundary churn and classifies the bottleneck as **`ChurnSignature::OscillatingConflict`**.
2. `ExocortexKernel` transitions `clearance_gate` to **`RequireTheoryReconciliation`**.
3. The next mutation hook (`PreToolUse` / Pi `tool_call`) returns:
   ```json
   {
     "decision": "deny",
     "reason": "Clearance gate requires theory reconciliation before mutating artifacts",
     "systemMessage": "Symbiote detected OscillatingConflict across intents on src/scheduler.rs. Pause edits, inspect .symbiote/active_lens.md, confirm the shared invariant with the user, and call symbiote_reconcile_thesis."
   }
   ```
4. The agent calls `symbiote_get_component_theory`, asks the user to choose or unify the invariant, and commits the consensus via `symbiote_reconcile_thesis`:
   ```json
   {
     "name": "symbiote_reconcile_thesis",
     "arguments": {
       "thesis_id": "thesis_scheduler_budget",
       "scope_id": "runtime_core",
       "updated_statement": "Prioritize bounded memory allocation via pre-allocated ring buffers to satisfy latency budget"
     }
   }
   ```
   Crystallization ($\Theta$) updates, the conflict clears, and implementation resumes cleanly.

*(Similarly, under sustained session strain or posture divergence, Symbiote emits `AllowedWithFriction` advisory context so the agent checks alignment before compounding drift.)*

---

### Example 3: Stopping Circular Agent Thrashing (`BlindDrift`)

When an AI agent gets stuck in a loop — making repeated unverified edits to `src/parser.rs` while convergence $\eta$ drops and `cargo test parser` remains unrun:

1. Each file mutation hook updates churn and lowers rolling $\eta$. Once `accumulated_churn` crosses `churn_threshold` (or $\eta < 0.35$) without a passing verification, `slice_bottleneck()` flags **`ChurnSignature::BlindDrift`**.
2. `symbioted hook pre-tool-use` blocks further blind `edit_file` / `write_file` attempts:
   ```json
   {
     "decision": "deny",
     "reason": "RequireVerification on art_parser",
     "systemMessage": "Unverified churn budget exhausted on src/parser.rs. Required verification: cargo test parser"
   }
   ```
3. **Verification escape hatch:** When the agent proposes `run_command` with `"cargo test parser"` (or calls `symbiote_check_mutation` with `escape_hatch: true` / `ActionKind::ExecuteVerification`), Symbiote **allows** it (`{"decision": "allow"}`).
4. Once `cargo test parser` passes and `symbiote_record_verification` records `passed: true`, leaf churn clears, $\eta$ recovers, and normal edits unlock automatically.

---

### Example 4: Recursive Federation Across Projects (`Session -> Repo -> Project -> MetaFederation`)

Mount nested scopes explicitly or let `symbioted` auto-discover ancestor `.symbiote/project_graph.bin` directories:

```powershell
# Level 3: Organization / Work Environment root
symbioted init --workspace C:\src --scope work_environment --arena-id eng_workspace

# Level 2: Multi-repo Product Platform
symbioted init --workspace C:\src\platform --scope project --arena-id platform_core --parent eng_workspace

# Level 1: Shared Auth Repository & Downstream Web Client Repository
symbioted init --workspace C:\src\platform\auth-service --scope repository --arena-id repo_auth --parent platform_core
symbioted init --workspace C:\src\platform\web-client --scope repository --arena-id repo_web --parent platform_core

# Level 0: Focused Session Arena inside auth-service
symbioted init --workspace C:\src\platform\auth-service --scope session --arena-id sess_oauth_v2 --parent repo_auth

# Inspect recursive alignment and rolled-up bottlenecks
symbioted inspect --workspace C:\src\platform\auth-service
```

If an upstream `BoundaryContract` change in `repo_auth` breaks downstream contract checks in `repo_web`, `symbiote_get_federated_alignment` surfaces a **`BoundaryShockwave`** warning across the `Project` and `MetaFederation` scopes — without ever leaking internal source file paths upward.

---

## CLI Reference (`symbioted`)

| Command | Description |
| :--- | :--- |
| `symbioted init [--workspace <path>] [--scope <session\|repository\|project\|work_environment>] [--parent <id>] [--arena-id <id>] [--churn-threshold <f32>]` | Initialize `.symbiote/project_graph.bin` (or `.symbiote/sessions/<id>.bin` for sessions) and project `.symbiote/active_lens.md`. |
| `symbioted inspect [--workspace <path>] [--json]` | Display active arena metadata, node counts, $\eta$, $\Theta$, active bottleneck, clearance gate, and discovered 4-layer federation metrics. |
| `symbioted mcp-stdio [--workspace <path>]` | Start the line-delimited JSON-RPC 2.0 MCP server over stdin/stdout. |
| `symbioted hook <session-start\|pre-invocation\|pre-tool-use\|post-tool-use> [--workspace <path>]` | Execute harness lifecycle hook evaluation over stdin/stdout JSON. |
| `symbioted recover-locks [--workspace <path>]` | Restore write permissions on any implementation files listed in `.symbiote/permission_lease.json` after a crash. |
| `symbioted feedback [--workspace <path>] [--title <text>] [--summary <text>] [--error <text>] [--repo <owner/name>] [--dry-run] [--yes]` | Build a sanitized GitHub issue preview (paths, usernames, emails, secrets, and graph identifiers stripped) and open it via `gh` only after approval. |

---

## Session Benchmarks

To validate Symbiote's epistemic metric claims against realistic session replay traces (`benches/fixtures/sessions/`):

```powershell
# Run as an integration test (fails if any metric claim regresses)
cargo test --test session_benchmarks -- --nocapture

# Print the full Markdown scorecard
cargo bench --bench session_benchmarks
```

---

## Documentation & Contributing

- [Cross-Platform Install & Run Guide (`docs/INSTALL_AND_RUN.md`)](./docs/INSTALL_AND_RUN.md)
- [Technical Specification (`SPECS.md`)](./SPECS.md)
- [Contribution Guide (`CONTRIBUTING.md`)](./CONTRIBUTING.md)
- [MIT License](./LICENSE) *(or workspace crate licenses in `Cargo.toml`)*
