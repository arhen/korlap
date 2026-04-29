<script lang="ts">
  import { type WorkspaceInfo, getModelLabel } from "$lib/ipc";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { Play, X, Trash2, Pencil, Lightbulb, BookOpen, CircleCheck, Circle, Loader2, GitBranch, ArrowRight } from "lucide-svelte";
  import { tooltip } from "$lib/actions";

  interface Props {
    type: "todo" | "workspace";
    // Todo fields
    todoId?: string;
    title?: string;
    description?: string;
    imagePaths?: string[];
    planMode?: boolean;
    thinkingMode?: boolean;
    model?: string;
    ready?: boolean;
    repoName?: string;
    // Workspace fields
    workspace?: WorkspaceInfo;
    isCreating?: boolean;
    needsApproval?: boolean;
    needsHuman?: string;
    needsMerge?: boolean;
    // Common
    focused?: boolean;
    onClick?: (e: MouseEvent) => void;
    onAction?: () => void;
    onEdit?: () => void;
    onRemove?: () => void;
    onToggleReady?: () => void;
    onContinue?: () => void;
    autopilotEnabled?: boolean;
  }

  let {
    type,
    todoId,
    title,
    description,
    imagePaths,
    planMode = false,
    thinkingMode = false,
    model = "",
    ready = false,
    repoName,
    workspace,
    isCreating = false,
    needsApproval = false,
    needsHuman,
    needsMerge = false,
    focused = false,
    onClick,
    onAction,
    onEdit,
    onRemove,
    onToggleReady,
    onContinue,
    autopilotEnabled = false,
  }: Props = $props();

  let elapsed = $state("");
  let interval: ReturnType<typeof setInterval> | undefined;

  $effect(() => {
    if (type === "workspace" && workspace?.status === "running" && !needsApproval) {
      const start = workspace.created_at * 1000;
      function update() {
        const mins = Math.floor((Date.now() - start) / 60000);
        elapsed = mins < 1 ? "<1m" : `${mins}m`;
      }
      update();
      interval = setInterval(update, 30000);
      return () => { if (interval) clearInterval(interval); };
    } else {
      elapsed = "";
      if (interval) { clearInterval(interval); interval = undefined; }
    }
  });
</script>

{#if type === "todo"}
  <div class="card todo-card" class:ready class:focused>
    <span class="card-title">{title}</span>
    {#if description}
      <span class="card-desc">{description}</span>
    {/if}
    {#if planMode || thinkingMode || model}
      <div class="card-mode-badges">
        {#if thinkingMode}
          <span class="card-mode-badge"><Lightbulb size={10} strokeWidth={2} /> Thinking</span>
        {/if}
        {#if planMode}
          <span class="card-mode-badge"><BookOpen size={10} strokeWidth={2} /> Plan</span>
        {/if}
        {#if model}
          <span class="card-mode-badge">{getModelLabel(model)}</span>
        {/if}
      </div>
    {/if}
    {#if imagePaths && imagePaths.length > 0}
      <div class="card-images">
        {#each imagePaths as path (path)}
          <img class="card-image-thumb" src={convertFileSrc(path)} alt="Attached" />
        {/each}
      </div>
    {/if}
    <div class="card-actions">
      <button class="ready-btn" class:checked={ready} onclick={onToggleReady} use:tooltip={{ text: ready ? "Unmark ready" : "Mark ready" }}>
        {#if ready}
          <CircleCheck size={13} />
        {:else}
          <Circle size={13} />
        {/if}
        Ready
      </button>
      <button class="spawn-btn" onclick={onAction} use:tooltip={{ text: "Start agent" }}>
        <Play size={11} /> Start
      </button>
      {#if onEdit}
        <button class="edit-btn" onclick={onEdit} use:tooltip={{ text: "Edit" }}>
          <Pencil size={11} />
        </button>
      {/if}
      <button class="remove-btn" onclick={onRemove} use:tooltip={{ text: "Remove" }}>
        <X size={11} />
      </button>
    </div>
  </div>
{:else if workspace}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  {@const phaseStatus = (workspace.phase_status ?? "").toLowerCase()}
  {@const showSpinner = workspace.status === "running" && !needsApproval && !needsHuman}
  <div class="card ws-card" class:focused onclick={(e) => onClick?.(e)}>
    <div class="card-top">
      {#if showSpinner}
        <span class="ws-spinner" use:tooltip={{ text: "In progress" }}>
          <Loader2 size={11} strokeWidth={2.5} />
        </span>
      {:else}
        <span
          class="ws-dot"
          class:creating={isCreating}
          class:need-approval={needsApproval}
        ></span>
      {/if}
      <span class="card-status-headline">
        {#if needsHuman || needsApproval}
          <span class="status-text needs-you" use:tooltip={{ text: needsHuman || "Plan needs approval" }}>Needs You</span>
        {:else if needsMerge}
          <span class="status-text need-merge" use:tooltip={{ text: "PR awaiting merge from service owner — contact them" }}>Need Merge</span>
        {:else if phaseStatus === "completed"}
          <span class="status-text done">Completed</span>
        {:else if workspace.status === "running"}
          <span class="status-text progress">Running · {elapsed}</span>
        {:else if phaseStatus === "idle"}
          <span class="status-text neutral">Idle</span>
        {:else}
          <span class="status-text neutral">Waiting</span>
        {/if}
      </span>
      {#if onRemove}
        <button class="ws-remove-btn" onclick={(e) => { e.stopPropagation(); onRemove(); }} use:tooltip={{ text: "Remove workspace" }}>
          <Trash2 size={11} />
        </button>
      {/if}
    </div>
    <div class="card-title-line">{workspace.task_title ?? workspace.name}</div>
    <div class="card-bottom">
      <span class="card-branch"><GitBranch size={11} strokeWidth={2} /> {workspace.branch}</span>
      {#if workspace.task_type}
        <span class="card-type-badge">{workspace.task_type}</span>
      {/if}
    </div>
    {#if onContinue && workspace.status !== "running" && !isCreating && workspace.phase !== "todo" && workspace.phase !== "completion"}
      <button
        type="button"
        class="card-continue-btn"
        disabled={autopilotEnabled}
        onclick={(e) => { e.stopPropagation(); if (!autopilotEnabled) onContinue?.(); }}
        use:tooltip={autopilotEnabled ? { text: "Autopilot is driving — disable to continue manually" } : { text: "" }}
      >
        Continue <ArrowRight size={11} strokeWidth={2} />
      </button>
    {/if}
  </div>
{/if}

<style>
  .card {
    padding: 0.6rem 0.65rem;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 6px;
  }

  .card.focused {
    border-color: color-mix(in srgb, var(--accent) 60%, transparent);
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 30%, transparent);
  }

  .ws-card {
    cursor: pointer;
    transition: border-color 0.15s;
  }

  .ws-card:hover {
    border-color: var(--border-light);
    background: var(--bg-hover);
  }

  .todo-card {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }

  .todo-card.ready {
    border-color: color-mix(in srgb, var(--status-ok) 40%, transparent);
  }

  .card-title {
    font-size: 0.82rem;
    font-weight: 600;
    color: var(--text-bright);
    line-height: 1.3;
    word-break: break-word;
  }

  .card-desc {
    font-size: 0.72rem;
    color: var(--text-secondary);
    line-height: 1.35;
    white-space: pre-wrap;
    word-break: break-word;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .card-mode-badges {
    display: flex;
    gap: 0.25rem;
    flex-wrap: wrap;
  }

  .card-mode-badge {
    display: inline-flex;
    align-items: center;
    gap: 0.2rem;
    font-size: 0.62rem;
    font-weight: 500;
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
    border-radius: 8px;
    padding: 0.05rem 0.35rem;
    line-height: 1.3;
  }

  .card-images {
    display: flex;
    gap: 0.25rem;
    flex-wrap: wrap;
    margin-top: 0.1rem;
  }

  .card-image-thumb {
    width: 36px;
    height: 36px;
    object-fit: cover;
    border-radius: 4px;
    border: 1px solid var(--border-light);
  }

  .card-actions {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    margin-top: 0.2rem;
  }

  .ready-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.3rem 0.5rem;
    background: transparent;
    border: 1px solid var(--border-light);
    border-radius: 6px;
    color: var(--text-muted);
    font-family: inherit;
    font-size: 0.7rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, color 0.15s, border-color 0.15s;
  }

  .ready-btn:hover {
    color: var(--text-secondary);
    border-color: color-mix(in srgb, var(--status-ok) 40%, transparent);
    background: color-mix(in srgb, var(--status-ok) 6%, transparent);
  }

  .ready-btn.checked {
    color: var(--status-ok);
    border-color: color-mix(in srgb, var(--status-ok) 40%, transparent);
    background: color-mix(in srgb, var(--status-ok) 10%, transparent);
  }

  .ready-btn.checked:hover {
    background: color-mix(in srgb, var(--status-ok) 16%, transparent);
  }

  .spawn-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.3rem 0.55rem;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: 6px;
    color: var(--accent);
    font-family: inherit;
    font-size: 0.7rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s;
  }

  .spawn-btn:hover {
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
    background: color-mix(in srgb, var(--accent) 20%, transparent);
  }

  .edit-btn {
    display: inline-flex;
    align-items: center;
    padding: 0.3rem;
    background: transparent;
    border: none;
    border-radius: 4px;
    color: var(--text-muted);
    cursor: pointer;
  }

  .edit-btn:hover {
    color: var(--text-primary);
    background: var(--bg-hover);
  }

  .remove-btn {
    display: inline-flex;
    align-items: center;
    padding: 0.3rem;
    background: transparent;
    border: none;
    border-radius: 4px;
    color: var(--text-muted);
    cursor: pointer;
    margin-left: auto;
  }

  .remove-btn:hover {
    color: var(--diff-del);
    background: var(--bg-hover);
  }

  .ws-remove-btn {
    display: flex;
    align-items: center;
    padding: 0.2rem;
    background: transparent;
    border: none;
    border-radius: 4px;
    color: var(--text-muted);
    cursor: pointer;
    flex-shrink: 0;
    opacity: 0;
    transition: opacity 0.15s, color 0.15s, background 0.15s;
  }

  .ws-card:hover .ws-remove-btn {
    opacity: 1;
  }

  .ws-remove-btn:hover {
    color: var(--diff-del);
    background: var(--bg-hover);
  }

  .card-top {
    display: flex;
    align-items: center;
    gap: 0.4rem;
  }

  .card-top.has-title {
    align-items: flex-start;
  }

  .card-top.has-title .ws-dot {
    margin-top: 0.35rem;
  }

  .ws-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--status-ok);
  }

  .ws-dot.running {
    background: var(--accent);
    box-shadow: 0 0 6px color-mix(in srgb, var(--accent) 50%, transparent);
    animation: pulse 2s ease-in-out infinite;
  }

  .ws-dot.creating {
    background: var(--accent);
    animation: pulse 1s ease-in-out infinite;
  }

  .ws-dot.need-approval {
    background: #f59e0b;
    box-shadow: 0 0 6px color-mix(in srgb, #f59e0b 50%, transparent);
    animation: pulse 2s ease-in-out infinite;
  }

  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.4; }
  }

  .ws-spinner {
    display: inline-flex;
    align-items: center;
    color: var(--accent);
    animation: spin 1s linear infinite;
    flex-shrink: 0;
  }
  @keyframes spin {
    to { transform: rotate(360deg); }
  }

  .card-status-headline {
    flex: 1;
    display: inline-flex;
    align-items: center;
    min-width: 0;
  }
  .status-text {
    font-size: 0.72rem;
    font-weight: 500;
    color: var(--text-secondary);
    line-height: 1.35;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .status-text.needs-you {
    color: #ef4444;
    cursor: help;
  }
  .status-text.done {
    color: #10b981;
  }
  .status-text.progress {
    color: var(--accent);
  }
  .status-text.neutral {
    color: var(--text-secondary);
  }
  .status-text.need-merge {
    color: #f59e0b;
    cursor: help;
  }

  .card-title-line {
    font-size: 0.8rem;
    color: var(--text-primary);
    font-weight: 500;
    line-height: 1.3;
    overflow: hidden;
    text-overflow: ellipsis;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    word-break: break-word;
  }

  .card-name {
    flex: 1;
    font-size: 0.8rem;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .card-name.has-title {
    font-size: 0.82rem;
    font-weight: 600;
    color: var(--text-bright);
    line-height: 1.3;
    word-break: break-word;
    white-space: normal;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
  }

  .card-elapsed {
    font-size: 0.65rem;
    color: var(--text-dim);
    font-family: var(--font-mono);
    flex-shrink: 0;
  }

  .card-approval-badge {
    font-size: 0.6rem;
    font-weight: 600;
    color: #f59e0b;
    background: color-mix(in srgb, #f59e0b 10%, transparent);
    border: 1px solid color-mix(in srgb, #f59e0b 25%, transparent);
    border-radius: 4px;
    padding: 0.1rem 0.35rem;
    flex-shrink: 0;
  }

  .card-needs-human-badge {
    font-size: 0.6rem;
    font-weight: 600;
    color: #ef4444;
    background: color-mix(in srgb, #ef4444 12%, transparent);
    border: 1px solid color-mix(in srgb, #ef4444 30%, transparent);
    border-radius: 4px;
    padding: 0.1rem 0.35rem;
    flex-shrink: 0;
    cursor: help;
  }

  .card-status-pill {
    font-size: 0.6rem;
    font-weight: 600;
    border-radius: 4px;
    padding: 0.1rem 0.35rem;
    flex-shrink: 0;
    border: 1px solid transparent;
  }
  .card-status-pill.card-status-done {
    color: #10b981;
    background: color-mix(in srgb, #10b981 12%, transparent);
    border-color: color-mix(in srgb, #10b981 30%, transparent);
  }
  .card-status-pill.card-status-progress {
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--text-secondary) 10%, transparent);
    border-color: color-mix(in srgb, var(--text-secondary) 22%, transparent);
  }

  .card-task-desc {
    font-size: 0.72rem;
    color: var(--text-secondary);
    line-height: 1.35;
    white-space: pre-wrap;
    word-break: break-word;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    margin-top: 0.2rem;
    padding-left: calc(6px + 0.4rem);
  }

  .card-bottom {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    margin-top: 0.3rem;
  }

  .card-branch {
    font-size: 0.65rem;
    font-family: var(--font-mono);
    color: var(--text-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    flex: 1;
    min-width: 0;
  }
  .card-branch :global(svg) {
    flex-shrink: 0;
    opacity: 0.7;
  }

  .card-continue-btn {
    margin-top: 0.45rem;
    width: 100%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.3rem;
    padding: 0.35rem 0.6rem;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent);
    border-radius: 6px;
    color: var(--accent);
    font-family: inherit;
    font-size: 0.7rem;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.15s, border-color 0.15s;
  }
  .card-continue-btn:hover:not(:disabled) {
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
  .card-continue-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--text-secondary) 6%, transparent);
    border-color: color-mix(in srgb, var(--text-secondary) 18%, transparent);
  }

  .card-type-badge {
    font-size: 0.6rem;
    font-weight: 500;
    color: var(--text-muted);
    background: var(--border);
    border-radius: 4px;
    padding: 0.1rem 0.35rem;
    text-transform: capitalize;
    flex-shrink: 0;
  }
</style>
