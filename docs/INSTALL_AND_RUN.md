# Symbiote Cross-Platform Install & Run Guide

This guide covers installing prerequisites, building, running the full local verification suite, and operating the `symbioted` governance daemon (formerly referred to as `symbiote_workd` in early workspace drafts) across **Windows**, **Linux**, and **macOS**.

All tests and verification scripts run **100% offline** with deterministic `HeuristicOnly` semantic providers—no external LLM endpoint or GPU is required.

---

## 1. Windows (PowerShell)

### Prerequisites
1. Install **Visual Studio C++ Build Tools (MSVC)** (required for the `x86_64-pc-windows-msvc` linker):
   ```powershell
   winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   ```
2. Install **Rust (`rustup`)** and required components (`rustfmt`, `clippy`):
   ```powershell
   winget install Rustlang.Rustup
   # Restart PowerShell so cargo/rustup are on PATH, then:
   rustup default stable
   rustup component add rustfmt clippy
   ```

### Clone, Verify, and Build
```powershell
git clone https://github.com/olveirap/symbiote.git
Set-Location symbiote

# Run the exact CI verification gate locally (fmt, no_std check, clippy, workspace tests, E2E stories)
.\scripts\verify_local.ps1

# Or run individual cargo commands:
cargo test --workspace
cargo test --test e2e_work_stories
cargo install --path crates/symbioted --locked
symbioted --version
```

### Run `symbioted` on Windows
```powershell
# Initialize governance state (.symbiote/project_graph.bin + .symbiote/active_lens.md)
symbioted init --workspace . --scope repository

# Inspect metrics, active bottlenecks, and recursive federation status
symbioted inspect --workspace .

# Start the JSON-RPC 2.0 MCP server over stdin/stdout (used by Pi / AGY / IDE clients)
symbioted mcp-stdio --workspace .

# Recover any read-only implementation locks left behind by an abrupt daemon crash
symbioted recover-locks --workspace .
```

---

## 4. Operator Control Plane (`serve-ipc` + `tui`) & `githubnext/projections`

- **Ring 1 (Advisory):** MCP tools (`symbiote_*`) and `.symbiote/active_lens.md`.
- **Ring 2 & 3 (Authoritative):** `$PATH` shims (`symbioted shim`) and passive FS watcher + `.symbiote/permission_lease.json` OS read-only locks.
- **Start the local IPC daemon & TUI:**
  ```powershell
  symbioted serve-ipc --workspace .
  symbioted tui --workspace .          # add --quiet for 0-motion mode
  ```
  Keybinds: `[t]` multi-session theory coalescing tab, `[c]` end-of-session receipt modal, `[m]` toggle quiet mode, `[p]` open external `githubnext/projections` comparison viewer (pinned CLI version `0.1.0`; gracefully falls back offline when `.projections/` artifacts are absent).


---

## 2. Linux (Ubuntu / Debian & Fedora / Arch)

### Prerequisites
- **Ubuntu / Debian:**
  ```bash
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config curl git
  ```
- **Fedora:**
  ```bash
  sudo dnf groupinstall -y "Development Tools"
  sudo dnf install -y pkg-config curl git
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S --needed base-devel pkgconf curl git
  ```
- **Install Rust (`rustup`) + components:**
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  source "$HOME/.cargo/env"
  rustup default stable
  rustup component add rustfmt clippy
  ```

### Clone, Verify, and Build
```bash
git clone https://github.com/olveirap/symbiote.git
cd symbiote

chmod +x scripts/verify_local.sh
./scripts/verify_local.sh

# Or run individual cargo commands:
cargo test --workspace
cargo test --test e2e_work_stories
cargo install --path crates/symbioted --locked
symbioted --version
```

### Run `symbioted` on Linux
```bash
symbioted init --workspace . --scope repository
symbioted inspect --workspace .
symbioted mcp-stdio --workspace .
symbioted recover-locks --workspace .
```

---

## 4. Operator Control Plane (`serve-ipc` + `tui`) & `githubnext/projections`

- **Ring 1 (Advisory):** MCP tools (`symbiote_*`) and `.symbiote/active_lens.md`.
- **Ring 2 & 3 (Authoritative):** `$PATH` shims (`symbioted shim`) and passive FS watcher + `.symbiote/permission_lease.json` OS read-only locks.
- **Start the local IPC daemon & TUI:**
  ```powershell
  symbioted serve-ipc --workspace .
  symbioted tui --workspace .          # add --quiet for 0-motion mode
  ```
  Keybinds: `[t]` multi-session theory coalescing tab, `[c]` end-of-session receipt modal, `[m]` toggle quiet mode, `[p]` open external `githubnext/projections` comparison viewer (pinned CLI version `0.1.0`; gracefully falls back offline when `.projections/` artifacts are absent).


---

## 3. macOS (Apple Silicon & Intel)

### Prerequisites
1. Install **Xcode Command Line Tools**:
   ```bash
   xcode-select --install
   ```
2. Install **Rust (`rustup`)** + components:
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
   source "$HOME/.cargo/env"
   rustup default stable
   rustup component add rustfmt clippy
   ```

### Clone, Verify, and Build
```bash
git clone https://github.com/olveirap/symbiote.git
cd symbiote

chmod +x scripts/verify_local.sh
./scripts/verify_local.sh

# Or run individual cargo commands:
cargo test --workspace
cargo test --test e2e_work_stories
cargo install --path crates/symbioted --locked
symbioted --version
```

### Run `symbioted` on macOS
```bash
symbioted init --workspace . --scope repository
symbioted inspect --workspace .
symbioted mcp-stdio --workspace .
symbioted recover-locks --workspace .
```

---

## 4. Operator Control Plane (`serve-ipc` + `tui`) & `githubnext/projections`

- **Ring 1 (Advisory):** MCP tools (`symbiote_*`) and `.symbiote/active_lens.md`.
- **Ring 2 & 3 (Authoritative):** `$PATH` shims (`symbioted shim`) and passive FS watcher + `.symbiote/permission_lease.json` OS read-only locks.
- **Start the local IPC daemon & TUI:**
  ```powershell
  symbioted serve-ipc --workspace .
  symbioted tui --workspace .          # add --quiet for 0-motion mode
  ```
  Keybinds: `[t]` multi-session theory coalescing tab, `[c]` end-of-session receipt modal, `[m]` toggle quiet mode, `[p]` open external `githubnext/projections` comparison viewer (pinned CLI version `0.1.0`; gracefully falls back offline when `.projections/` artifacts are absent).

