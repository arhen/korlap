<script lang="ts">
  import { readWorkspaceFile } from "$lib/ipc";
  import { renderMarkdown } from "$lib/markdown";
  import { ChevronDown, FileText } from "lucide-svelte";

  interface Props {
    workspaceId: string;
    featureSlug: string;
  }

  let { workspaceId, featureSlug }: Props = $props();

  interface PrdSource {
    id: string;
    label: string;
    path: string;
  }

  function candidates(slug: string): PrdSource[] {
    return [
      { id: "main", label: "Main PRD", path: `docs/prd/${slug}.md` },
      { id: "web", label: "Web", path: `web/docs/prd/${slug}.md` },
      { id: "api", label: "API", path: `api/docs/prd/${slug}.md` },
      { id: "ai", label: "AI Service", path: `ai-service/docs/prd/${slug}.md` },
      { id: "data", label: "Data Service", path: `data-service/docs/prd/${slug}.md` },
    ];
  }

  let available = $state<PrdSource[]>([]);
  let selected = $state<PrdSource | null>(null);
  let content = $state<string>("");
  let loading = $state(false);
  let dropdownOpen = $state(false);

  async function probe() {
    loading = true;
    available = [];
    selected = null;
    content = "";
    const list = candidates(featureSlug);
    for (const c of list) {
      try {
        const text = await readWorkspaceFile(workspaceId, c.path);
        if (text != null) {
          available.push(c);
        }
      } catch {
        // missing — skip
      }
    }
    if (available.length > 0) {
      await select(available[0]);
    }
    loading = false;
  }

  async function select(source: PrdSource) {
    selected = source;
    dropdownOpen = false;
    try {
      content = await readWorkspaceFile(workspaceId, source.path);
    } catch (e) {
      content = `_Failed to read ${source.path}: ${e}_`;
    }
  }

  $effect(() => {
    void workspaceId;
    void featureSlug;
    probe();
  });

  function handleWindowClick() {
    if (dropdownOpen) dropdownOpen = false;
  }
</script>

<svelte:window onclick={handleWindowClick} />

<div class="prd-view">
  {#if loading}
    <div class="prd-empty">Loading…</div>
  {:else if available.length === 0}
    <div class="prd-empty">
      <FileText size={28} strokeWidth={1.5} />
      <p>No PRD found</p>
      <span class="prd-empty-hint">Expected at <code>docs/prd/{featureSlug}.md</code> or per-service paths.</span>
    </div>
  {:else}
    <div class="prd-toolbar">
      <div class="prd-dropdown">
        <button
          type="button"
          class="prd-dropdown-btn"
          onclick={(e) => { e.stopPropagation(); dropdownOpen = !dropdownOpen; }}
        >
          <FileText size={12} strokeWidth={2} />
          {selected?.label ?? "Select PRD"}
          <ChevronDown size={12} strokeWidth={2} />
        </button>
        {#if dropdownOpen}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="prd-dropdown-menu" onclick={(e) => e.stopPropagation()}>
            {#each available as source (source.id)}
              <button
                type="button"
                class="prd-dropdown-item"
                class:active={selected?.id === source.id}
                onclick={() => select(source)}
              >
                <span class="prd-item-label">{source.label}</span>
                <span class="prd-item-path">{source.path}</span>
              </button>
            {/each}
          </div>
        {/if}
      </div>
      {#if selected}
        <span class="prd-current-path">{selected.path}</span>
      {/if}
    </div>
    <div class="prd-body markdown-body">
      {@html renderMarkdown(content)}
    </div>
  {/if}
</div>

<style>
  .prd-view {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
  }

  .prd-empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.45rem;
    color: var(--text-secondary);
    font-size: 0.85rem;
  }
  .prd-empty p {
    margin: 0;
    font-weight: 500;
  }
  .prd-empty-hint {
    font-size: 0.72rem;
    color: var(--text-dim);
  }
  .prd-empty-hint code {
    font-family: var(--font-mono);
    background: var(--bg-card);
    padding: 0.05rem 0.3rem;
    border-radius: 4px;
  }

  .prd-toolbar {
    display: flex;
    align-items: center;
    gap: 0.65rem;
    padding: 0.5rem 0.85rem;
    border-bottom: 1px solid var(--border);
    background: var(--bg-base);
    flex-shrink: 0;
  }

  .prd-dropdown {
    position: relative;
  }
  .prd-dropdown-btn {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0.3rem 0.6rem;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--text-primary);
    font-family: inherit;
    font-size: 0.75rem;
    cursor: pointer;
  }
  .prd-dropdown-btn:hover {
    border-color: var(--border-light);
  }
  .prd-dropdown-menu {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    min-width: 220px;
    background: var(--bg-base);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
    z-index: 20;
    overflow: hidden;
  }
  .prd-dropdown-item {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.1rem;
    padding: 0.45rem 0.65rem;
    background: transparent;
    border: none;
    cursor: pointer;
    color: var(--text-primary);
    font-family: inherit;
    text-align: left;
  }
  .prd-dropdown-item:hover,
  .prd-dropdown-item.active {
    background: color-mix(in srgb, var(--accent) 12%, transparent);
  }
  .prd-item-label {
    font-size: 0.78rem;
    font-weight: 600;
  }
  .prd-item-path {
    font-size: 0.66rem;
    color: var(--text-dim);
    font-family: var(--font-mono);
  }

  .prd-current-path {
    font-size: 0.7rem;
    color: var(--text-dim);
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .prd-body {
    flex: 1;
    overflow: auto;
    padding: 1rem 1.5rem;
    font-size: 0.85rem;
    line-height: 1.55;
    color: var(--text-primary);
  }
  .prd-body :global(h1),
  .prd-body :global(h2),
  .prd-body :global(h3) {
    margin: 1.2rem 0 0.6rem;
  }
  .prd-body :global(code) {
    font-family: var(--font-mono);
    background: var(--bg-card);
    padding: 0.05rem 0.35rem;
    border-radius: 4px;
    font-size: 0.85em;
  }
  .prd-body :global(pre) {
    background: var(--bg-card);
    padding: 0.7rem 0.85rem;
    border-radius: 6px;
    overflow-x: auto;
  }
</style>
