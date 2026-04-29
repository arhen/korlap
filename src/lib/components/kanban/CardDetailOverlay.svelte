<script lang="ts">
  import type { WorkspaceInfo, WorkflowPhase } from "$lib/ipc";
  import { PHASE_LABELS } from "$lib/ipc";
  import { renderMarkdown } from "$lib/markdown";
  import { externalLinks } from "$lib/actions";
  import { X, ArrowRight, GitBranch, Layers, Hash, Activity } from "lucide-svelte";

  const PHASE_ORDER: WorkflowPhase[] = [
    "brainstorming",
    "prd_creation",
    "prd_splitting",
    "implementation",
    "pr_submission",
    "pr_review",
    "completion",
  ];

  interface Props {
    workspace: WorkspaceInfo;
    isCreating?: boolean;
    needsApproval?: boolean;
    needsMerge?: boolean;
    needsHuman?: string | null;
    autopilotEnabled?: boolean;
    prdFilePath?: string | null;
    onGoToWorkspace: () => void;
    onContinue?: () => void;
    onViewPrd?: () => void;
    onClose: () => void;
  }

  let {
    workspace,
    isCreating = false,
    needsApproval = false,
    needsMerge = false,
    needsHuman = null,
    autopilotEnabled = false,
    prdFilePath = null,
    onGoToWorkspace,
    onContinue,
    onViewPrd,
    onClose,
  }: Props = $props();

  function statusLabel(): string {
    if (isCreating) return "Creating";
    if (needsHuman) return "Needs You";
    if (needsApproval) return "Need Approval";
    if (needsMerge) return "Need Merge";
    if (workspace.status === "running") return "Running";
    return "Waiting";
  }

  function phaseStatusLabel(): string {
    if (needsMerge) return "Need Merge";
    const ps = (workspace.phase_status ?? "").toLowerCase();
    if (ps === "completed") return "Completed";
    if (ps === "inprogress" || ps === "in_progress" || ps === "in-progress") return "In Progress";
    if (ps === "idle") return "Idle";
    return "";
  }

  function phaseStatusTone(): string {
    if (needsMerge) return "phase-status-need-merge";
    const ps = (workspace.phase_status ?? "").toLowerCase();
    if (ps === "completed") return "phase-status-done";
    if (ps === "idle") return "phase-status-idle";
    if (ps === "inprogress" || ps === "in_progress" || ps === "in-progress") return "phase-status-progress";
    return "phase-status-neutral";
  }

  function statusClass(): string {
    if (isCreating) return "creating";
    if (needsHuman) return "needs-you";
    if (needsApproval) return "need-approval";
    if (needsMerge) return "need-merge";
    if (workspace.status === "running") return "running";
    return "waiting";
  }

  function elapsed(): string {
    if (workspace.status !== "running") return "";
    const mins = Math.floor((Date.now() - workspace.created_at * 1000) / 60000);
    return mins < 1 ? "<1m" : `${mins}m`;
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") onClose();
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="overlay" onclick={onClose}>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="dialog" onclick={(e) => e.stopPropagation()}>
    <div class="dialog-header">
      <div class="status-badge {statusClass()}">
        <span class="status-dot"></span>
        {statusLabel()}
        {#if workspace.status === "running"}
          <span class="status-elapsed">{elapsed()}</span>
        {/if}
      </div>
      <button class="close-btn" onclick={onClose}>
        <X size={16} />
      </button>
    </div>

    <div class="dialog-body">
      <h2 class="ws-title">{workspace.task_title ?? workspace.name}</h2>

      {#if workspace.task_description}
        <div class="ws-description markdown-body" use:externalLinks>{@html renderMarkdown(workspace.task_description)}</div>
      {/if}

      <div class="detail-rows">
        <div class="detail-row phase-row">
          <Layers size={13} />
          <span class="detail-label">Phase</span>
          <span class="detail-value phase-badge">{PHASE_LABELS[workspace.phase] ?? workspace.phase}</span>
          {#if onContinue && workspace.status !== "running" && !isCreating && workspace.phase !== "todo" && workspace.phase !== "completion"}
            <button
              class="continue-btn"
              disabled={autopilotEnabled}
              onclick={onContinue}
              title={autopilotEnabled ? "Disabled while autopilot is on" : (needsApproval ? "Approve and continue" : "Continue working on this phase")}
            >
              <ArrowRight size={13} />
              Continue
            </button>
          {/if}
        </div>

        <div class="detail-row">
          <GitBranch size={13} />
          <span class="detail-label">Branch</span>
          <span class="detail-value mono">{workspace.branch}</span>
        </div>

        {#if workspace.feature_slug}
          <div class="detail-row">
            <Hash size={13} />
            <span class="detail-label">Slug</span>
            <span class="detail-value mono">{workspace.feature_slug}</span>
          </div>
        {/if}

        {#if phaseStatusLabel()}
          <div class="detail-row">
            <Activity size={13} />
            <span class="detail-label">Status</span>
            <span class="phase-status-pill {phaseStatusTone()}">{phaseStatusLabel()}</span>
          </div>
        {/if}

        {#if workspace.prd_url}
          <div class="detail-row">
            <span class="detail-label">PRD</span>
            <a class="detail-value prd-link" href={workspace.prd_url} target="_blank" rel="noopener">
              {workspace.prd_url}
            </a>
          </div>
        {/if}

        {#if workspace.skip_wireframe}
          <div class="detail-row">
            <span class="detail-label">Wireframe</span>
            <span class="detail-value skip-badge">Skipped</span>
          </div>
        {/if}
      </div>
    </div>

    <div class="dialog-footer">
      {#if needsApproval && prdFilePath}
        <span class="shortcut-hint">Agent is waiting for approval</span>
        <button class="view-prd-btn" onclick={onViewPrd}>
          View PRD
        </button>
      {:else}
        <span class="shortcut-hint">Tip: <kbd>&#8984;</kbd>+click card to open directly</span>
      {/if}
      {#if workspace.phase === "todo" || !workspace.jj_workspace_path}
        <button class="go-btn" disabled title="Workspace setup in progress — wait for the JJ workspace to be created">
          Setting up workspace…
        </button>
      {:else}
        <button class="go-btn" onclick={onGoToWorkspace}>
          Go to workspace
          <ArrowRight size={14} />
        </button>
      {/if}
    </div>
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .dialog {
    width: 420px;
    max-width: 90vw;
    max-height: 80vh;
    display: flex;
    flex-direction: column;
    background: color-mix(in srgb, var(--bg-sidebar) 97%, white);
    border: 0.5px solid color-mix(in srgb, var(--border-light) 60%, transparent);
    border-radius: 12px;
    box-shadow:
      0 0 0 0.5px rgba(0, 0, 0, 0.3),
      0 8px 32px rgba(0, 0, 0, 0.45),
      0 2px 8px rgba(0, 0, 0, 0.2);
    overflow: hidden;
  }

  .dialog-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0.75rem 0.75rem 0 0.85rem;
  }

  .status-badge {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    font-size: 0.68rem;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-dim);
  }

  .phase-status-pill {
    padding: 0.15rem 0.55rem;
    border-radius: 10px;
    font-size: 0.7rem;
    font-weight: 600;
    letter-spacing: 0.02em;
    border: 1px solid transparent;
    width: fit-content;
  }
  .phase-status-pill.phase-status-done {
    color: #10b981;
    background: color-mix(in srgb, #10b981 10%, transparent);
    border-color: color-mix(in srgb, #10b981 30%, transparent);
  }
  .phase-status-pill.phase-status-needs {
    color: #ef4444;
    background: color-mix(in srgb, #ef4444 10%, transparent);
    border-color: color-mix(in srgb, #ef4444 30%, transparent);
  }
  .phase-status-pill.phase-status-neutral {
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--text-secondary) 8%, transparent);
    border-color: color-mix(in srgb, var(--text-secondary) 20%, transparent);
  }
  .phase-status-pill.phase-status-idle {
    color: #f59e0b;
    background: color-mix(in srgb, #f59e0b 10%, transparent);
    border-color: color-mix(in srgb, #f59e0b 30%, transparent);
  }
  .phase-status-pill.phase-status-progress {
    color: #3b82f6;
    background: color-mix(in srgb, #3b82f6 10%, transparent);
    border-color: color-mix(in srgb, #3b82f6 30%, transparent);
  }
  .phase-status-pill.phase-status-need-merge {
    color: #f59e0b;
    background: color-mix(in srgb, #f59e0b 10%, transparent);
    border-color: color-mix(in srgb, #f59e0b 30%, transparent);
  }

  .status-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .status-badge.running .status-dot {
    background: var(--accent);
    box-shadow: 0 0 6px color-mix(in srgb, var(--accent) 50%, transparent);
    animation: pulse 2s ease-in-out infinite;
  }
  .status-badge.running { color: var(--accent); }

  .status-badge.creating .status-dot {
    background: var(--accent);
    animation: pulse 1s ease-in-out infinite;
  }
  .status-badge.creating { color: var(--accent); }

  .status-badge.waiting .status-dot {
    background: var(--status-ok);
  }
  .status-badge.waiting { color: var(--status-ok); }

  .status-badge.need-approval .status-dot {
    background: #f59e0b;
    box-shadow: 0 0 6px color-mix(in srgb, #f59e0b 50%, transparent);
    animation: pulse 2s ease-in-out infinite;
  }
  .status-badge.need-approval { color: #f59e0b; }

  .status-badge.needs-you .status-dot {
    background: #ef4444;
    box-shadow: 0 0 6px color-mix(in srgb, #ef4444 50%, transparent);
    animation: pulse 2s ease-in-out infinite;
  }
  .status-badge.needs-you { color: #ef4444; }

  .status-badge.need-merge .status-dot {
    background: #f59e0b;
    box-shadow: 0 0 6px color-mix(in srgb, #f59e0b 50%, transparent);
    animation: pulse 2s ease-in-out infinite;
  }
  .status-badge.need-merge { color: #f59e0b; }

  .status-elapsed {
    font-family: var(--font-mono);
    font-size: 0.62rem;
    opacity: 0.7;
  }

  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.4; }
  }

  .close-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    padding: 0;
    background: transparent;
    border: none;
    border-radius: 6px;
    color: var(--text-dim);
    cursor: pointer;
  }

  .close-btn:hover {
    background: var(--border);
    color: var(--text-primary);
  }

  .dialog-body {
    padding: 0.6rem 0.85rem 0.75rem;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .ws-title {
    font-size: 1rem;
    font-weight: 600;
    color: var(--text-bright);
    line-height: 1.35;
    margin: 0;
    word-break: break-word;
  }

  .ws-description {
    font-size: 0.8rem;
    color: var(--text-secondary);
    line-height: 1.45;
    margin: 0.4rem 0 0;
    word-break: break-word;
    overflow-y: auto;
    min-height: 0;
  }

  .markdown-body :global(h1),
  .markdown-body :global(h2),
  .markdown-body :global(h3),
  .markdown-body :global(h4) {
    margin: 0.5rem 0 0.2rem;
    color: var(--text-bright);
    font-weight: 600;
    line-height: 1.3;
  }

  .markdown-body :global(h1) { font-size: 0.95rem; }
  .markdown-body :global(h2) { font-size: 0.88rem; }
  .markdown-body :global(h3) { font-size: 0.82rem; }
  .markdown-body :global(h4) { font-size: 0.8rem; }

  .markdown-body :global(> h1:first-child),
  .markdown-body :global(> h2:first-child),
  .markdown-body :global(> h3:first-child),
  .markdown-body :global(> h4:first-child) {
    margin-top: 0;
  }

  .markdown-body :global(p) {
    margin: 0.25rem 0;
    line-height: 1.5;
  }

  .markdown-body :global(> p:first-child) { margin-top: 0; }
  .markdown-body :global(> p:last-child) { margin-bottom: 0; }

  .markdown-body :global(ul),
  .markdown-body :global(ol) {
    margin: 0.25rem 0;
    padding-left: 1.3rem;
  }

  .markdown-body :global(li) {
    margin: 0.1rem 0;
    line-height: 1.45;
  }

  .markdown-body :global(strong) {
    color: var(--text-bright);
    font-weight: 600;
  }

  .markdown-body :global(a) {
    color: var(--accent);
    text-decoration: none;
  }

  .markdown-body :global(a:hover) {
    text-decoration: underline;
  }

  .markdown-body :global(code) {
    font-family: var(--font-mono);
    font-size: 0.75rem;
    background: var(--bg-active);
    border: 1px solid var(--border);
    border-radius: 3px;
    padding: 0.08rem 0.3rem;
    color: var(--text-bright);
  }

  .markdown-body :global(pre) {
    margin: 0.3rem 0;
    padding: 0.5rem 0.65rem;
    background: var(--bg-sidebar);
    border: 1px solid var(--border);
    border-radius: 6px;
    overflow-x: auto;
    line-height: 1.45;
  }

  .markdown-body :global(pre code) {
    background: none;
    border: none;
    border-radius: 0;
    padding: 0;
    font-size: 0.73rem;
    color: var(--text-primary);
  }

  .detail-rows {
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
    margin-top: 0.85rem;
    padding-top: 0.7rem;
    border-top: 1px solid var(--border);
  }

  .detail-row {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    font-size: 0.75rem;
    color: var(--text-dim);
  }

  .detail-row.phase-row {
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .detail-label {
    min-width: 50px;
    color: var(--text-dim);
  }

  .detail-value {
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .detail-value.mono {
    font-family: var(--font-mono);
    font-size: 0.72rem;
  }

  .phase-badge {
    font-size: 0.7rem;
    font-weight: 600;
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
    border-radius: 4px;
    padding: 0.1rem 0.4rem;
    text-transform: capitalize;
  }

  .continue-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.2rem 0.45rem;
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 25%, transparent);
    border-radius: 5px;
    color: var(--accent);
    font-family: inherit;
    font-size: 0.68rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s;
    margin-left: auto;
  }

  .continue-btn:hover:not(:disabled) {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .continue-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .advance-phase-btn:hover {
    background: color-mix(in srgb, var(--status-ok) 20%, transparent);
    border-color: color-mix(in srgb, var(--status-ok) 40%, transparent);
  }

  .skip-badge {
    font-size: 0.68rem;
    font-weight: 500;
    color: var(--text-muted);
    background: var(--border);
    border-radius: 4px;
    padding: 0.1rem 0.4rem;
  }

  .prd-link {
    color: var(--accent);
    text-decoration: none;
    font-size: 0.72rem;
  }
  .prd-link:hover {
    text-decoration: underline;
  }

  .dialog-footer {
    padding: 0 0.85rem 0.75rem;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 0.6rem;
  }

  .shortcut-hint {
    font-size: 0.68rem;
    color: var(--text-dim);
    opacity: 0.6;
    margin-right: auto;
  }

  .shortcut-hint kbd {
    font-family: var(--font-mono);
    font-size: 0.64rem;
    padding: 0.08rem 0.25rem;
    background: color-mix(in srgb, var(--border) 50%, transparent);
    border: 0.5px solid var(--border);
    border-radius: 3px;
  }

  .go-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    padding: 0.45rem 0.85rem;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: 6px;
    color: var(--accent);
    font-family: inherit;
    font-size: 0.78rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s;
  }

  .go-btn:hover:not(:disabled) {
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }

  .go-btn:disabled {
    opacity: 0.5;
    cursor: not-allowed;
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--text-secondary) 8%, transparent);
    border-color: color-mix(in srgb, var(--text-secondary) 20%, transparent);
  }

  .approval-actions {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }

  .approve-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    padding: 0.45rem 0.85rem;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: 6px;
    color: var(--accent);
    font-family: inherit;
    font-size: 0.78rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s;
  }

  .approve-btn:hover {
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }

  .view-prd-btn {
    display: inline-flex;
    align-items: center;
    padding: 0.45rem 0.75rem;
    background: transparent;
    border: 1px solid var(--border-light);
    border-radius: 6px;
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 0.78rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s, color 0.15s;
  }

  .view-prd-btn:hover {
    color: var(--text-primary);
    border-color: color-mix(in srgb, var(--text-primary) 30%, transparent);
    background: var(--bg-hover);
  }
</style>
