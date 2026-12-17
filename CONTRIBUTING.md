# Contributing to Symbiote

Thank you for helping improve Symbiote. Because Symbiote itself enforces epistemic rigor, verification discipline, and clean scope boundaries, contributions follow the same workflow.

## 1. Repository Layout

- `crates/symbiote_core/` — `#![no_std]` epistemic graph ($C$), 4-layer `ArenaScope` (`Session -> Repository -> Project -> WorkEnvironment`), distillation & ingest logic, Ed25519 continuity codecs.
- `crates/symbiote_semantic_provider/` — Local semantic vector projection and deterministic test providers.
- `crates/mod_sensory_ingest/` — Zero-text telemetry verification, Ed25519 envelopes, and ingest plugins.
- `crates/mod_exocortex/` — Governance kernel, arena drivers (MCP workstation, comms, embodied rig), `.symbiote/project_graph.bin` persistence, and `FederatedConsensusEngine`.
- `crates/symbioted/` — Standalone CLI, `mcp-stdio` JSON-RPC 2.0 server, and harness hook runner.
- `extensions/`, `skills/`, `prompts/`, `package.json` — Pi harness integration package.
- `plugin.json`, `mcp_config.json`, `hooks.json`, `rules/AGENTS.md` — AGY CLI plugin bundle.
- `tests/` — Workspace-level integration suites (`harness_interposition`, `multi_session_churn`, `recursive_hierarchy`).

## 2. Development Workflow (Gitflow + Worktrees)

1. Branch new features from `develop` using isolated Git worktrees:
   ```powershell
   git worktree add ..\symbiote.worktrees\feat-my-change -b feat/my-change develop
   Set-Location ..\symbiote.worktrees\feat-my-change
   ```
2. Follow Test-Driven Development (TDD):
   - Reproduce bugs with a failing test case before implementing a fix.
   - Add unit or scenario tests covering every new CLI subcommand, MCP tool parameter, hook branch, or graph rule.
3. Update `SPECS.md`, `skills/symbiote/SKILL.md`, and `README.md` whenever behavior, schemas, or CLI flags change.

## 3. Verification Checklist

Run the full verification matrix inside your worktree before opening a Pull Request:

```powershell
# 1. Verify no_std core portability
cargo check -p symbiote_core --no-default-features --locked

# 2. Strict compiler warnings check across all crates and integration targets
$env:RUSTFLAGS = "-D warnings"
cargo check --workspace --all-targets --locked

# 3. Clippy static analysis
cargo clippy --workspace --all-targets --locked -- -D warnings

# 4. Run full unit, scenario, and workspace integration test suites
cargo test --workspace --locked
```

Also validate JSON manifests after editing plugin or Pi package configuration:

```powershell
Get-Content package.json, plugin.json, mcp_config.json, hooks.json -Raw | ForEach-Object { $null = $_ | ConvertFrom-Json }
```

## 4. Submitting a Pull Request

1. Keep commits focused and well-scoped.
2. Push your feature branch and open a PR targeting `develop`:
   ```powershell
   gh pr create --base develop --head feat/my-change --title "feat: short summary"
   ```
3. Include exact test counts and relevant CLI/hook output in the PR description.
