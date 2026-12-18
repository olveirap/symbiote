//! Automated work-safe hygiene guard verifying zero V-Pet, RPG, hardware-vault,
//! oath/crucible, sanctuary, or personal-life terminology leaks into `symbiote`.

use std::fs;
use std::path::Path;

const FORBIDDEN_TOKENS: &[&str] = &[
    "v-pet",
    "vpet",
    "tamagotchi",
    "digital-symbiote",
    "manifestationcartridge",
    "atlasdescriptor",
    "assetmanifestlock",
    "behavioralpolarity",
    "oathdeclaration",
    "cruciblewindow",
    "oathsource",
    "cruciblewincondition",
    "trialcommitmenttype",
    "candidateoathconfirmation",
    "activecrucible",
    "crest_awakened",
    "corrupted_evolution",
    "elem_steel",
    "elem_electric",
    "elem_water",
    "elem_ice",
    "elem_fire",
    "elem_earth",
    "elem_wind",
    "elem_light",
    "elem_dark",
    "vaultleasetampered",
    "readonlysanctuary",
    "flag_sanctuary_active",
    "restorativesanctuary",
    "leisureandsanctuary",
    "kinetichighintensity",
    "somaticendurance",
    "embodiedhardwarearenadriver",
    "commscloudarenadriver",
    "embed_text(",
    "cosine_similarity_384",
    "deterministic_trigram_embedding",
];

fn visit(dir: &Path, root: &Path, violations: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".git" || name == "target" || name == ".symbiote" {
            continue;
        }
        if path.is_dir() {
            visit(&path, root, violations);
            continue;
        }
        if name == "Cargo.lock" || name == "work_safe_hygiene.rs" {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "rs" | "toml" | "md") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        for (line_idx, line) in content.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            for &tok in FORBIDDEN_TOKENS {
                if lower.contains(tok) {
                    violations.push(format!("{rel}:{}: contains '{tok}'", line_idx + 1));
                }
            }
        }
    }
}

#[test]
fn repo_contains_zero_non_work_safe_tokens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut violations = Vec::new();
    visit(root, root, &mut violations);
    assert!(
        violations.is_empty(),
        "Work-safe hygiene violations found:\n{}",
        violations.join("\n")
    );
}
