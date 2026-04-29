> [!WARNING]
> Alpha-quality software. Major parts written by Claude. Usable for the maintainer's workflows. Expect breaking changes anytime.

# Korlap

A macOS kanban app for running multiple [Claude Code](https://docs.anthropic.com/en/docs/claude-code) agents in parallel, each isolated in its own `git worktree`.

<img width="1380" height="889" alt="image" src="https://github.com/user-attachments/assets/a94561fe-9831-46cf-b31f-5c2e12678f4c" />

<img width="1380" height="889" alt="image" src="https://github.com/user-attachments/assets/b19b4714-e2db-418e-8a82-dacd943a31e3" />

Built with Tauri v2, Svelte 5, and Rust. Primary support for macOS.

## What it does

Korlap puts the developer in the role of orchestrator. You define tasks, spawn agents explicitly, and review their output. Nothing runs without your intent.

Two modes:
- **Plan** — kanban board where each card is a task for an AI agent. Moving a card to "In Progress" creates a workspace: a git worktree on its own branch with a dedicated agent.
- **Work** — interact with individual agents, read diffs, run scripts, review changes before merge.

The kanban board is for AI agents. Each task maps to an isolated workspace.

## Features

### Task board & workspaces
- Four-column kanban (Todo, In Progress, Review, Done) drives agent lifecycle.
- Arrow-key navigation, drag-and-drop, markdown task descriptions.
- Each agent gets a full worktree on a dedicated branch.
- Combo workspace creation from multiple PRs.
- PR checkout creates review workspaces from open PRs.
- Manual checkout dialog for custom branch names.
- Jira import for task ingest.

### Agent interaction
- Structured chat from `--output-format stream-json`, rendered as a rich message list.
- Model selector per chat / per task (Opus, Sonnet, Haiku).
- Compact prompts + Haiku for utility commands cut token usage.
- Per-workspace token consumption tracking.
- Queued messages with "Send now" button.
- ⌘J toggles and focuses the chat pane.
- Codex agent support alongside Claude.
- Autopilot mode with staging workspace.

### Code intelligence
- LSP integration (Rust, TypeScript, Python, etc.) — hover, goto-def, diagnostics, rename — for both agent and human use.
- LSP server stop/restart controls.
- Diff viewer with syntax highlighting, go-to-line, "open in files".
- CodeMirror 6 editor with YAML and other language support.
- Repo-level file browser, terminal, and script runner in plan mode.
- Fuzzy file search (⌘F) and grep content search (⇧⌘F).
- Dotfiles visible in browser and search.

### Review flow
- Opus-powered diff evaluation before merge.
- Quote-from-diff to chat.

### Scripting & terminals
- Multiple named run scripts with stop capability.
- Streaming output popover for script runs.
- ⌘R runs/stops scripts in both plan and workspace mode.
- xterm.js terminals via raw PTY.
- Fish, zsh, bash shells supported. Login shell env captured for spawned processes.

### MCP & integrations
- Built-in MCP server exposes todos, files, LSP to agents.
- Third-party MCP server config with OAuth support.
- `gh` profile binding per repo — tokens scoped per org, never globally mutated.
- Git hosting abstracted behind a `GitServiceProvider` trait.

### UI
- Custom tooltip system with keyboard shortcut badges.
- Multiple themes including slate high-contrast.
- Breadcrumb navigation between plan and work modes.
- Unified toolbar for pane tabs and terminal toggle.

The name comes from Indonesian *koordinator lapangan* (field coordinator) — the person who orchestrates parallel operations on the ground.

## Prerequisites

- [Bun](https://bun.sh/)
- [Rust](https://rustup.rs/) (stable)
- [Claude Code CLI](https://docs.anthropic.com/en/docs/claude-code) authenticated
- [GitHub CLI](https://cli.github.com/) (`gh`) for profile switching

## Getting started

```bash
bun install
bun tauri dev          # dev mode
bun tauri build        # bundle
```

Open the app, add a repo via folder picker, create your first workspace.

## Tech stack

| Layer | Choice |
|-------|--------|
| Shell | Tauri v2 |
| UI | Svelte 5 (runes) |
| Runtime | Bun |
| Styling | Plain CSS + theme tokens |
| Editor | CodeMirror 6 |
| Terminal | xterm.js |
| Code intel | LSP |

## Contributing

Do your best not to get rejected.

## License

MIT
