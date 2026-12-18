$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Push-Location $RepoRoot

try {
    $env:CARGO_TERM_COLOR = "always"
    $env:RUSTFLAGS = "-D warnings"

    function Invoke-CheckedStep {
        param(
            [Parameter(Mandatory = $true)][string]$Label,
            [Parameter(Mandatory = $true)][scriptblock]$Action
        )
        Write-Host "==> $Label" -ForegroundColor Cyan
        & $Action
        if ($LASTEXITCODE -ne 0) {
            throw "Step failed ($Label) with exit code $LASTEXITCODE"
        }
    }

    Invoke-CheckedStep "Format check (cargo fmt --all -- --check)" {
        cargo fmt --all -- --check
    }

    Invoke-CheckedStep "Check symbiote_core (--no-default-features / no_std)" {
        cargo check -p symbiote_core --no-default-features
    }

    Invoke-CheckedStep "Clippy lint check (cargo clippy --workspace --all-targets)" {
        cargo clippy --workspace --all-targets
    }

    Invoke-CheckedStep "Run full workspace test suite (cargo test --workspace)" {
        cargo test --workspace
    }

    Invoke-CheckedStep "Run E2E governance user stories (cargo test --test e2e_work_stories)" {
        cargo test --test e2e_work_stories
    }

    Write-Host "All Symbiote local verification checks passed." -ForegroundColor Green
}
finally {
    Pop-Location
}
