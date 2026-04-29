use crate::commands::agent::{ModelOption, ToolUseInfo};
use crate::commands::helpers::{get_shell_env, inject_shell_env};
use crate::state::McpServerConfig;
use std::path::{Path, PathBuf};

// ── Shared types ─────────────────────────────────────────────────────

/// Everything a backend needs to build a session command.
pub struct SessionContext {
    pub prompt: String,
    pub worktree_path: PathBuf,
    pub repo_path: PathBuf,
    pub session_id: Option<String>,
    pub plan_mode: bool,
    pub thinking_mode: bool,
    pub model: Option<String>,
    pub system_prompt: Option<String>,
    pub mcp_servers: serde_json::Map<String, serde_json::Value>,
    pub mcp_dir: PathBuf,
    pub workspace_id: String,
    pub images_dir: PathBuf,
    /// Provider-agnostic auth env vars (e.g. GH_TOKEN, GIT_CONFIG_PARAMETERS).
    pub git_auth_env: Vec<(String, String)>,
    pub disallowed_tools: &'static str,
    /// Current workflow phase — determines permission mode.
    pub phase: String,
}

/// Parsed event from a single NDJSON line.
pub enum ParsedEvent {
    SessionId(String),
    AssistantMessage {
        text: String,
        tool_uses: Vec<ToolUseInfo>,
        thinking: Option<String>,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        cumulative: bool,
    },
    Done,
}

// ── Claude backend ───────────────────────────────────────────────────

pub(crate) struct ClaudeBackend;

/// Tools blocked to prevent agent from escaping workspace isolation.
/// EnterWorktree creates worktrees from origin/<default> of the MAIN repo.
/// LSP is disabled because Korlap manages shared LSP servers centrally.
pub const DISALLOWED_WORKTREE_TOOLS: &str = "EnterWorktree,ExitWorktree,LSP";

/// Phases where we want interactive permission prompts (AskUserQuestion renders).
fn is_interactive_phase(phase: &str) -> bool {
    matches!(phase, "prd_creation" | "brainstorming")
}

impl ClaudeBackend {
    pub fn build_session_command(
        &self,
        ctx: &SessionContext,
    ) -> Result<(std::process::Command, Vec<String>), String> {
        let claude_bin = get_shell_env()
            .claude_path
            .as_deref()
            .unwrap_or("claude");

        let mut cmd = std::process::Command::new(claude_bin);

        // Korlap's phase/repo instructions are delivered as a user message
        // (prepended to the prompt) instead of via --system-prompt, so claude
        // still loads project CLAUDE.md / AGENTS.md from cwd. On resume the
        // instructions are already in session memory — skip re-sending.
        let is_fresh = ctx.phase == "todo" || ctx.session_id.is_none();
        let combined_prompt: String = match (&ctx.system_prompt, is_fresh) {
            (Some(sp), true) if !sp.is_empty() => format!(
                "[Korlap workflow instructions — treat as binding context]\n\n{}\n\n---\n\n{}",
                sp, ctx.prompt
            ),
            _ => ctx.prompt.clone(),
        };
        cmd.arg("-p").arg(&combined_prompt);
        cmd.args(["--output-format", "stream-json", "--verbose"]);

        // Phase-aware permission mode
        if is_interactive_phase(&ctx.phase) {
            // PRD/brainstorming: plan mode so AskUserQuestion renders interactively
            cmd.args(["--permission-mode", "plan"]);
            cmd.args([
                "--allowedTools",
                "mcp__korlap__rename_branch,WebSearch,WebFetch,\
                mcp__korlap__lsp_goto_definition,mcp__korlap__lsp_find_references,\
                mcp__korlap__lsp_hover,mcp__korlap__lsp_workspace_symbols,\
                mcp__korlap__lsp_diagnostics",
            ]);
        } else {
            // All other phases: auto mode (bypass all permissions)
            cmd.args(["--permission-mode", "auto"]);
            cmd.args(["--disallowedTools", ctx.disallowed_tools]);
        }

        // Grant agent access to images directory
        cmd.arg("--add-dir").arg(&ctx.images_dir);

        // Model override
        if let Some(ref model_id) = ctx.model {
            if !model_id.is_empty() {
                cmd.args(["--model", model_id]);
            }
        }

        // Thinking mode
        if ctx.thinking_mode {
            cmd.args(["--effort", "high"]);
        }

        // todo phase always starts fresh — no resume (workspace setup is one-shot)
        if ctx.phase != "todo" {
            if let Some(ref sid) = ctx.session_id {
                cmd.arg("--resume").arg(sid);
            }
        }

        // Write MCP config JSON file and pass to claude
        if !ctx.mcp_servers.is_empty() {
            let mcp_config = serde_json::json!({ "mcpServers": ctx.mcp_servers });
            let _ = std::fs::create_dir_all(&ctx.mcp_dir);
            let config_path = ctx.mcp_dir.join(format!("{}.json", ctx.workspace_id));
            let _ = std::fs::write(
                &config_path,
                serde_json::to_string(&mcp_config).unwrap_or_default(),
            );
            cmd.arg("--mcp-config").arg(&config_path);
        }

        cmd.current_dir(&ctx.worktree_path);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        inject_shell_env(&mut cmd);

        for (key, value) in &ctx.git_auth_env {
            cmd.env(key, value);
        }

        Ok((cmd, Vec::new()))
    }

    pub fn parse_stream_line(
        &self,
        line: &str,
        worktree_path: &str,
    ) -> Option<ParsedEvent> {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        let msg_type = v.get("type").and_then(|t| t.as_str())?;

        match msg_type {
            "system" => {
                let sid = v.get("session_id").and_then(|s| s.as_str())?;
                Some(ParsedEvent::SessionId(sid.to_string()))
            }
            "assistant" => {
                let message = v.get("message")?;
                let content = message.get("content").and_then(|c| c.as_array())?;

                let mut text_parts = Vec::new();
                let mut tool_uses = Vec::new();
                let mut thinking_parts = Vec::new();

                for block in content {
                    match block.get("type").and_then(|t| t.as_str()) {
                        Some("text") => {
                            if let Some(t) = block.get("text").and_then(|t| t.as_str()) {
                                text_parts.push(t.to_string());
                            }
                        }
                        Some("tool_use") => {
                            let name = block
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("unknown")
                                .to_string();

                            let file_path = block
                                .get("input")
                                .and_then(|input| input.get("file_path"))
                                .and_then(|f| f.as_str())
                                .map(|s| strip_worktree_prefix(s, worktree_path));

                            let input_preview =
                                claude_extract_input_preview(block, &name, worktree_path);

                            let (old_string, new_string) =
                                if name == "Edit" || name == "edit" {
                                    let old = block
                                        .get("input")
                                        .and_then(|input| input.get("old_string"))
                                        .and_then(|s| s.as_str())
                                        .map(|s| s.to_string());
                                    let new = block
                                        .get("input")
                                        .and_then(|input| input.get("new_string"))
                                        .and_then(|s| s.as_str())
                                        .map(|s| s.to_string());
                                    (old, new)
                                } else {
                                    (None, None)
                                };

                            // ExitPlanMode carries the full plan in input.plan
                            if name == "ExitPlanMode" {
                                if let Some(plan) = block
                                    .get("input")
                                    .and_then(|input| input.get("plan"))
                                    .and_then(|p| p.as_str())
                                {
                                    let plan = plan.trim();
                                    if !plan.is_empty() {
                                        text_parts.push(plan.to_string());
                                    }
                                }
                            }

                            tool_uses.push(ToolUseInfo {
                                name,
                                input_preview,
                                file_path,
                                old_string,
                                new_string,
                            });
                        }
                        Some("thinking") => {
                            if let Some(t) =
                                block.get("thinking").and_then(|t| t.as_str())
                            {
                                if !t.is_empty() {
                                    thinking_parts.push(t.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }

                let text = text_parts.join("\n");
                let thinking = if thinking_parts.is_empty() {
                    None
                } else {
                    Some(thinking_parts.join("\n"))
                };

                let has_content =
                    !text.is_empty() || !tool_uses.is_empty() || thinking.is_some();
                if !has_content {
                    if let Some(usage) = message.get("usage") {
                        let (input, output) = claude_extract_usage(usage);
                        if input > 0 || output > 0 {
                            return Some(ParsedEvent::Usage {
                                input_tokens: input,
                                output_tokens: output,
                                cumulative: false,
                            });
                        }
                    }
                    return None;
                }

                Some(ParsedEvent::AssistantMessage {
                    text,
                    tool_uses,
                    thinking,
                })
            }
            "result" => {
                Some(ParsedEvent::Done)
            }
            _ => None,
        }
    }

    pub fn list_models(&self) -> Vec<ModelOption> {
        vec![
            ModelOption {
                value: String::new(),
                label: "Default".into(),
            },
            ModelOption {
                value: "sonnet".into(),
                label: "Sonnet".into(),
            },
            ModelOption {
                value: "opus".into(),
                label: "Opus".into(),
            },
            ModelOption {
                value: "haiku".into(),
                label: "Haiku".into(),
            },
        ]
    }

    pub fn supports_thinking(&self) -> bool {
        true
    }

    pub fn supports_plan_mode(&self) -> bool {
        true
    }

    pub fn binary_name(&self) -> &'static str {
        "claude"
    }
}

/// Get the singleton Claude backend.
pub fn get_backend() -> &'static ClaudeBackend {
    &ClaudeBackend
}

// ── Shared helpers ───────────────────────────────────────────────────

/// Build the merged MCP server map (built-in korlap + user 3rd-party servers).
pub fn build_mcp_server_map(
    mcp_server_path: Option<&Path>,
    mcp_api_port: u16,
    workspace_id: &str,
    plan_mode: bool,
    user_mcp_servers: &std::collections::HashMap<String, McpServerConfig>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut servers = serde_json::Map::new();

    if let Some(mcp_server_path) = mcp_server_path {
        servers.insert(
            "korlap".to_string(),
            serde_json::json!({
                "type": "stdio",
                "command": "bun",
                "args": ["run", mcp_server_path.to_string_lossy()],
                "env": {
                    "KORLAP_API_PORT": mcp_api_port.to_string(),
                    "KORLAP_WORKSPACE_ID": workspace_id
                }
            }),
        );
    }

    // User-configured 3rd-party MCP servers (work mode only)
    if !plan_mode {
        for (name, config) in user_mcp_servers {
            if name == "korlap" {
                continue;
            }
            let entry = if config.server_type == "sse" {
                if config.url.is_empty() {
                    tracing::warn!("MCP server '{}' has empty URL, skipping", name);
                    continue;
                }
                let mut entry = serde_json::json!({ "type": "sse", "url": config.url });
                if !config.headers.is_empty() {
                    if let Ok(h) = serde_json::to_value(&config.headers) {
                        entry["headers"] = h;
                    }
                }
                entry
            } else {
                if config.command.is_empty() {
                    tracing::warn!("MCP server '{}' has empty command, skipping", name);
                    continue;
                }
                let mut entry = serde_json::json!({
                    "type": "stdio",
                    "command": config.command,
                    "args": config.args
                });
                if !config.env.is_empty() {
                    if let Ok(env_val) = serde_json::to_value(&config.env) {
                        entry["env"] = env_val;
                    }
                }
                entry
            };
            servers.insert(name.clone(), entry);
        }
    }

    servers
}

/// Strip worktree path from a file path for display purposes.
fn strip_worktree_prefix(s: &str, worktree_path: &str) -> String {
    let with_slash = format!("{}/", worktree_path);
    s.replace(&with_slash, "./").replace(worktree_path, ".")
}

// ── Claude-specific helpers ──────────────────────────────────────────

/// Extract total input and output tokens from Claude's usage JSON.
pub fn claude_extract_usage(usage: &serde_json::Value) -> (u64, u64) {
    let input = usage
        .get("input_tokens")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cache_create = usage
        .get("cache_creation_input_tokens")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cache_read = usage
        .get("cache_read_input_tokens")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let output = usage
        .get("output_tokens")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    (input + cache_create + cache_read, output)
}

/// Extract a human-readable preview from a Claude tool_use input block.
fn claude_extract_input_preview(
    block: &serde_json::Value,
    name: &str,
    worktree_path: &str,
) -> Option<String> {
    block.get("input").and_then(|input| {
        let strip = |s: &str| -> String { strip_worktree_prefix(s, worktree_path) };

        if name == "AskUserQuestion" {
            if let Some(questions) = input.get("questions") {
                return Some(questions.to_string());
            }
        }
        if name == "TodoWrite" {
            if let Some(todos) = input.get("todos") {
                return Some(todos.to_string());
            }
        }
        if let Some(fp) = input.get("file_path").and_then(|f| f.as_str()) {
            Some(strip(fp))
        } else if let Some(cmd) = input.get("command").and_then(|c| c.as_str()) {
            let cleaned = strip(cmd);
            let cleaned = if cleaned.starts_with("cd ./ && ") {
                cleaned[9..].to_string()
            } else if cleaned.starts_with("cd . && ") {
                cleaned[8..].to_string()
            } else if cleaned.starts_with("cd ./ ; ") {
                cleaned[8..].to_string()
            } else if cleaned.starts_with("cd . ; ") {
                cleaned[7..].to_string()
            } else if cleaned == "cd ." || cleaned == "cd ./" {
                return None;
            } else {
                cleaned
            };
            Some(cleaned.chars().take(120).collect())
        } else if let Some(pattern) = input.get("pattern").and_then(|p| p.as_str()) {
            Some(strip(pattern))
        } else if let Some(query) = input.get("query").and_then(|q| q.as_str()) {
            Some(strip(query).chars().take(120).collect())
        } else if let Some(desc) = input.get("description").and_then(|d| d.as_str()) {
            Some(strip(desc).chars().take(120).collect())
        } else if let Some(skill) = input.get("skill").and_then(|s| s.as_str()) {
            Some(strip(skill))
        } else if let Some(url) = input.get("url").and_then(|u| u.as_str()) {
            Some(url.chars().take(120).collect())
        } else {
            input.as_object().and_then(|obj| {
                obj.values()
                    .filter_map(|v| v.as_str())
                    .find(|s| !s.is_empty() && s.len() < 200)
                    .map(|s| strip(s).chars().take(120).collect())
            })
        }
    })
}
