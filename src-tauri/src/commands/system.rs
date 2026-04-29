use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub struct RequiredTool {
    pub name: String,
    pub installed: bool,
    pub install_hint: String,
}

#[derive(Serialize)]
pub struct RequiredToolsCheck {
    pub all_installed: bool,
    pub tools: Vec<RequiredTool>,
}

fn which(bin: &str) -> bool {
    // Try `which` first; fall back to PATH scan.
    if let Ok(out) = std::process::Command::new("which").arg(bin).output() {
        if out.status.success() && !out.stdout.is_empty() {
            return true;
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            let candidate = Path::new(dir).join(bin);
            if candidate.exists() {
                return true;
            }
        }
    }
    false
}

#[tauri::command]
pub fn check_required_tools() -> Result<RequiredToolsCheck, String> {
    let tools = vec![
        RequiredTool {
            name: "git".into(),
            installed: which("git"),
            install_hint: "Install Xcode CLT: xcode-select --install".into(),
        },
        RequiredTool {
            name: "gh".into(),
            installed: which("gh"),
            install_hint: "brew install gh".into(),
        },
        RequiredTool {
            name: "lark-cli".into(),
            installed: which("lark-cli") || which("lark"),
            install_hint: "Install lark-cli per frndos onboarding docs".into(),
        },
        RequiredTool {
            name: "claude".into(),
            installed: which("claude"),
            install_hint: "Install Claude Code CLI: npm i -g @anthropic-ai/claude-code".into(),
        },
    ];
    let all_installed = tools.iter().all(|t| t.installed);
    Ok(RequiredToolsCheck { all_installed, tools })
}

#[derive(Serialize)]
pub struct FrndosRootCheck {
    pub valid: bool,
    pub reason: String,
}

/// Validate that `path` is a frndos meta-repo root. Marker: presence of
/// `.agentic-workflows` (file or dir) at the top level. Optionally also
/// allow a freshly cloned bare repo if it has the standard service dirs.
#[tauri::command]
pub fn validate_frndos_root(path: String) -> Result<FrndosRootCheck, String> {
    let p = Path::new(&path);
    if !p.exists() || !p.is_dir() {
        return Ok(FrndosRootCheck {
            valid: false,
            reason: "Not a directory".into(),
        });
    }
    if p.join(".agentic-workflows").exists() {
        return Ok(FrndosRootCheck { valid: true, reason: String::new() });
    }
    Ok(FrndosRootCheck {
        valid: false,
        reason: "Folder must contain .agentic-workflows".into(),
    })
}

#[derive(Serialize)]
pub struct SystemResources {
    pub cpu_cores: u32,
    pub memory_gb: f64,
    pub available_memory_gb: f64,
}

#[tauri::command]
pub fn get_system_resources() -> Result<SystemResources, String> {
    use sysinfo::System;
    let mut sys = System::new();
    sys.refresh_memory();

    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(4);
    let total_mem = sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0);
    let available_mem = sys.available_memory() as f64 / (1024.0 * 1024.0 * 1024.0);

    Ok(SystemResources {
        cpu_cores,
        memory_gb: (total_mem * 100.0).round() / 100.0,
        available_memory_gb: (available_mem * 100.0).round() / 100.0,
    })
}
