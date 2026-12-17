<script lang="ts">
  import { onMount } from 'svelte';
  import {
    clearResolvedIssues,
    createIssue,
    deleteIssue,
    listIssues,
    updateIssue,
  } from './api';
  import { captureAppContext, inspectElement } from './capture';
  import {
    formatIssuePrompt,
    formatOpenIssuesPrompt,
    formatTargetLabel,
    type DevIssue,
    type DevIssueContext,
    type DevIssueSeverity,
    type DevIssueTarget,
  } from './types';

  type DrawerTab = 'new' | 'queue';
  type QueueFilter = 'open' | 'resolved' | 'all';

  let drawerOpen = $state(false);
  let activeTab = $state<DrawerTab>('new');
  let picking = $state(false);

  let hoverTarget = $state<DevIssueTarget | null>(null);
  let pickedTarget = $state<DevIssueTarget | null>(null);
  let liveContext = $state<DevIssueContext>(captureAppContext());

  let severity = $state<DevIssueSeverity>('bug');
  let promptText = $state('');
  let attachmentDataUrl = $state<string | null>(null);
  let showContextDetails = $state(false);

  let submitting = $state(false);
  let statusMessage = $state<string | null>(null);
  let errorMessage = $state<string | null>(null);

  let issues = $state<DevIssue[]>([]);
  let queueFilter = $state<QueueFilter>('open');
  let loadingIssues = $state(false);

  const openCount = $derived(issues.filter((i) => i.status === 'open').length);
  const filteredIssues = $derived(
    queueFilter === 'all' ? issues : issues.filter((i) => i.status === queueFilter),
  );

  let statusTimer: ReturnType<typeof setTimeout> | null = null;

  function flashStatus(msg: string) {
    statusMessage = msg;
    errorMessage = null;
    if (statusTimer) clearTimeout(statusTimer);
    statusTimer = setTimeout(() => {
      statusMessage = null;
    }, 2600);
  }

  async function refreshIssues(quiet = true) {
    if (!quiet) loadingIssues = true;
    try {
      const data = await listIssues();
      issues = data.issues;
    } catch (err) {
      if (!quiet) {
        errorMessage = err instanceof Error ? err.message : 'Failed to load issues';
      }
    } finally {
      loadingIssues = false;
    }
  }

  function openDrawer(tab?: DrawerTab) {
    if (tab) activeTab = tab;
    picking = false;
    hoverTarget = null;
    liveContext = captureAppContext();
    drawerOpen = true;
    void refreshIssues(true);
  }

  function startPicking() {
    errorMessage = null;
    statusMessage = null;
    hoverTarget = null;
    drawerOpen = false;
    picking = true;
  }

  function stopPicking() {
    picking = false;
    hoverTarget = null;
  }

  function isOwnOverlayNode(node: EventTarget | null): boolean {
    if (!(node instanceof Element)) return false;
    return Boolean(node.closest('#tome-dev-issues-root'));
  }

  async function copyText(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      flashStatus(label);
    } catch {
      errorMessage = 'Clipboard copy failed (check browser permissions).';
    }
  }

  async function handleSubmit() {
    const trimmed = promptText.trim();
    if (!trimmed || submitting) return;

    submitting = true;
    errorMessage = null;
    try {
      const ctx = captureAppContext();
      liveContext = ctx;
      const created = await createIssue({
        prompt: trimmed,
        severity,
        target: pickedTarget,
        context: ctx,
        attachmentDataUrl,
      });
      issues = [created, ...issues];
      promptText = '';
      pickedTarget = null;
      attachmentDataUrl = null;
      flashStatus(`Queued ${created.id} in .tome-dev/issues.json`);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : 'Failed to save issue';
    } finally {
      submitting = false;
    }
  }

  async function handleCopyDraftPrompt() {
    const trimmed = promptText.trim();
    if (!trimmed) return;
    const ctx = captureAppContext();
    liveContext = ctx;
    const md = formatIssuePrompt({
      id: 'draft',
      severity,
      prompt: trimmed,
      target: pickedTarget,
      context: ctx,
      attachmentPath: null,
    });
    await copyText(md, 'Copied draft prompt');
  }

  async function handleToggleStatus(issue: DevIssue) {
    const nextStatus = issue.status === 'open' ? 'resolved' : 'open';
    try {
      const updated = await updateIssue(issue.id, { status: nextStatus });
      issues = issues.map((item) => (item.id === updated.id ? updated : item));
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : 'Failed to update issue';
    }
  }

  async function handleDelete(id: string) {
    try {
      await deleteIssue(id);
      issues = issues.filter((item) => item.id !== id);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : 'Failed to delete issue';
    }
  }

  async function handleClearResolved() {
    try {
      const res = await clearResolvedIssues();
      issues = issues.filter((item) => item.status !== 'resolved');
      flashStatus(`Cleared ${res.removed} resolved issue${res.removed === 1 ? '' : 's'}`);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : 'Failed to clear resolved issues';
    }
  }

  const ALLOWED_IMAGE_TYPES = new Set(['image/png', 'image/jpeg', 'image/webp']);

  function handlePaste(event: ClipboardEvent) {
    const items = event.clipboardData?.items;
    if (!items) return;
    for (const item of items) {
      if (item.type.startsWith('image/')) {
        event.preventDefault();
        if (!ALLOWED_IMAGE_TYPES.has(item.type)) {
          errorMessage = 'Unsupported image format (paste PNG, JPEG, or WebP).';
          break;
        }
        const file = item.getAsFile();
        if (!file) continue;
        const reader = new FileReader();
        reader.onload = () => {
          if (typeof reader.result === 'string') {
            attachmentDataUrl = reader.result;
            errorMessage = null;
          }
        };
        reader.readAsDataURL(file);
        break;
      }
    }
  }

  function attachmentSrc(attachmentPath: string | null): string | null {
    if (!attachmentPath) return null;
    const name = attachmentPath.split('/').pop();
    return name ? `/__tome-dev/attachments/${encodeURIComponent(name)}` : null;
  }

  function shortTime(iso: string): string {
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return iso;
    return date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  }

  // Global keyboard shortcuts & window focus refresh
  onMount(() => {
    void refreshIssues(true);

    const onFocus = () => {
      void refreshIssues(true);
    };

    const onGlobalKey = (event: KeyboardEvent) => {
      if (event.altKey && event.shiftKey && event.code === 'KeyI') {
        event.preventDefault();
        if (drawerOpen) {
          drawerOpen = false;
        } else {
          openDrawer();
        }
      } else if (event.altKey && event.shiftKey && event.code === 'KeyP') {
        event.preventDefault();
        if (picking) {
          stopPicking();
        } else {
          startPicking();
        }
      }
    };

    window.addEventListener('focus', onFocus);
    window.addEventListener('keydown', onGlobalKey);
    return () => {
      if (statusTimer) clearTimeout(statusTimer);
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('keydown', onGlobalKey);
    };
  });

  // Poll queue while drawer is open so changes made by agy show up live
  $effect(() => {
    if (!drawerOpen) return;
    const timer = setInterval(() => {
      void refreshIssues(true);
    }, 3000);
    return () => clearInterval(timer);
  });

  // Capture-phase element picker listeners
  $effect(() => {
    if (!picking) return;

    const onMouseMove = (event: MouseEvent) => {
      const el = document.elementFromPoint(event.clientX, event.clientY);
      if (!el || isOwnOverlayNode(el)) {
        hoverTarget = null;
        return;
      }
      hoverTarget = inspectElement(el);
    };

    const onClick = (event: MouseEvent) => {
      if (isOwnOverlayNode(event.target)) return;
      event.preventDefault();
      event.stopPropagation();
      event.stopImmediatePropagation();

      const el = document.elementFromPoint(event.clientX, event.clientY);
      if (el && !isOwnOverlayNode(el)) {
        pickedTarget = inspectElement(el);
      }
      liveContext = captureAppContext();
      picking = false;
      hoverTarget = null;
      activeTab = 'new';
      drawerOpen = true;
    };

    const suppressPointer = (event: Event) => {
      if (isOwnOverlayNode(event.target)) return;
      event.preventDefault();
      event.stopPropagation();
      event.stopImmediatePropagation();
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        stopPicking();
        drawerOpen = true;
      }
    };

    window.addEventListener('mousemove', onMouseMove, true);
    window.addEventListener('pointerdown', suppressPointer, true);
    window.addEventListener('mousedown', suppressPointer, true);
    window.addEventListener('click', onClick, true);
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.removeEventListener('mousemove', onMouseMove, true);
      window.removeEventListener('pointerdown', suppressPointer, true);
      window.removeEventListener('mousedown', suppressPointer, true);
      window.removeEventListener('click', onClick, true);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  });
</script>

{#if picking}
  <div class="tome-dev-picker-banner" role="status">
    <span>Click any element to select</span>
    {#if hoverTarget}
      <code>{formatTargetLabel(hoverTarget)}</code>
    {/if}
    <button type="button" class="tome-dev-btn" onclick={() => { stopPicking(); drawerOpen = true; }}>
      Cancel (Esc)
    </button>
  </div>

  {#if hoverTarget}
    <div
      class="tome-dev-highlight"
      style="left: {hoverTarget.rect.x}px; top: {hoverTarget.rect.y}px; width: {hoverTarget.rect.width}px; height: {hoverTarget.rect.height}px;"
    ></div>
    <div
      class="tome-dev-highlight-label"
      style="left: {Math.max(8, hoverTarget.rect.x)}px; top: {Math.max(8, hoverTarget.rect.y - 24)}px;"
    >
      {formatTargetLabel(hoverTarget)}
    </div>
  {/if}
{:else if !drawerOpen}
  <button
    type="button"
    class="tome-dev-pill"
    title="Open Dev Issue Picker (Alt+Shift+I) · Pick element (Alt+Shift+P)"
    onclick={() => openDrawer()}
  >
    <span class="tome-dev-pill-dot" aria-hidden="true"></span>
    <span>DEV · Issues</span>
    {#if openCount > 0}
      <span class="tome-dev-pill-badge">{openCount}</span>
    {/if}
  </button>
{:else}
  <aside class="tome-dev-drawer" aria-label="Dev Issue Picker">
    <div class="tome-dev-header">
      <div class="tome-dev-title">
        <span>Dev Issues</span>
        <span class="tome-dev-title-tag">DEV ONLY</span>
      </div>
      <div class="tome-dev-header-actions">
        <button type="button" class="tome-dev-btn" onclick={startPicking} title="Pick element (Alt+Shift+P)">
          Pick
        </button>
        <button type="button" class="tome-dev-btn tome-dev-btn-ghost" onclick={() => (drawerOpen = false)}>
          Close
        </button>
      </div>
    </div>

    <div class="tome-dev-tabs" role="tablist">
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'new'}
        class="tome-dev-tab"
        class:active={activeTab === 'new'}
        onclick={() => (activeTab = 'new')}
      >
        New Issue
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === 'queue'}
        class="tome-dev-tab"
        class:active={activeTab === 'queue'}
        onclick={() => {
          activeTab = 'queue';
          void refreshIssues(false);
        }}
      >
        Queue ({openCount})
      </button>
    </div>

    <div class="tome-dev-body">
      {#if statusMessage}
        <div class="tome-dev-status-msg">{statusMessage}</div>
      {/if}
      {#if errorMessage}
        <div class="tome-dev-error-msg">{errorMessage}</div>
      {/if}

      {#if activeTab === 'new'}
        <div class="tome-dev-card">
          <div class="tome-dev-row">
            <span class="tome-dev-muted">Target element</span>
            <div class="tome-dev-row-wrap">
              <button type="button" class="tome-dev-btn" onclick={startPicking}>
                {pickedTarget ? 'Re-pick' : 'Pick element'}
              </button>
              {#if pickedTarget}
                <button
                  type="button"
                  class="tome-dev-btn tome-dev-btn-ghost"
                  onclick={() => (pickedTarget = null)}
                >
                  Clear
                </button>
              {/if}
            </div>
          </div>

          {#if pickedTarget}
            <div class="tome-dev-loc">{formatTargetLabel(pickedTarget)}</div>
            <div class="tome-dev-mono tome-dev-muted" title={pickedTarget.selector}>
              {pickedTarget.selector} ({pickedTarget.rect.width}x{pickedTarget.rect.height}px)
            </div>
            {#if pickedTarget.componentStack.length > 0}
              <div class="tome-dev-row-wrap">
                {#each pickedTarget.componentStack.slice(0, 4) as entry (entry)}
                  <span class="tome-dev-chip" title={entry}>{entry}</span>
                {/each}
              </div>
            {/if}
            {#if pickedTarget.textSnippet}
              <div class="tome-dev-muted">"{pickedTarget.textSnippet}"</div>
            {/if}
          {:else}
            <div class="tome-dev-muted">
              Click <strong>Pick element</strong> (or press <code>Alt+Shift+P</code>) to attach a Svelte component &amp; line.
            </div>
          {/if}
        </div>

        <div class="tome-dev-sev-group" role="group" aria-label="Issue severity">
          {#each (['bug', 'polish', 'question'] as const) as sev (sev)}
            <button
              type="button"
              class="tome-dev-sev"
              class:active={severity === sev}
              data-sev={sev}
              onclick={() => (severity = sev)}
            >
              {sev}
            </button>
          {/each}
        </div>

        <textarea
          class="tome-dev-textarea"
          bind:value={promptText}
          onpaste={handlePaste}
          onkeydown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
              e.preventDefault();
              void handleSubmit();
            }
          }}
          placeholder="Describe what's wrong or what to change... (Paste an image screenshot here if helpful)"
        ></textarea>

        {#if attachmentDataUrl}
          <div class="tome-dev-card">
            <div class="tome-dev-row">
              <span class="tome-dev-muted">Pasted screenshot</span>
              <button
                type="button"
                class="tome-dev-btn tome-dev-btn-ghost"
                onclick={() => (attachmentDataUrl = null)}
              >
                Remove
              </button>
            </div>
            <img class="tome-dev-thumb" src={attachmentDataUrl} alt="Pasted screenshot preview" />
          </div>
        {/if}

        <div class="tome-dev-card">
          <button
            type="button"
            class="tome-dev-row tome-dev-btn-ghost"
            style="border:none;padding:0;background:transparent;cursor:pointer;text-align:left;width:100%;"
            onclick={() => {
              liveContext = captureAppContext();
              showContextDetails = !showContextDetails;
            }}
          >
            <span class="tome-dev-muted">
              Context: {liveContext.activeTab ?? liveContext.pathname}
              {#if liveContext.recentErrors.length > 0}
                · {liveContext.recentErrors.length} err
              {/if}
            </span>
            <span class="tome-dev-mono tome-dev-muted">{showContextDetails ? 'Hide' : 'Show'}</span>
          </button>

          {#if showContextDetails}
            <div class="tome-dev-mono tome-dev-muted">
              portfolio={liveContext.activePortfolio ?? 'none'} · theme={liveContext.theme} · {liveContext.viewport.width}x{liveContext.viewport.height}
            </div>
            {#if liveContext.recentErrors.length > 0}
              <div class="tome-dev-mono" style="color: var(--down); font-size: 10px;">
                {#each liveContext.recentErrors.slice(-3) as err, i (i)}
                  <div>[{err.kind}] {err.message}</div>
                {/each}
              </div>
            {/if}
          {/if}
        </div>

        <div class="tome-dev-row">
          <button
            type="button"
            class="tome-dev-btn"
            disabled={!promptText.trim()}
            onclick={() => void handleCopyDraftPrompt()}
          >
            Copy Prompt
          </button>
          <button
            type="button"
            class="tome-dev-btn tome-dev-btn-primary"
            disabled={!promptText.trim() || submitting}
            onclick={() => void handleSubmit()}
          >
            {submitting ? 'Saving...' : 'Queue Issue'}
          </button>
        </div>
      {:else}
        <div class="tome-dev-row">
          <div class="tome-dev-row-wrap">
            {#each (['open', 'resolved', 'all'] as const) as f (f)}
              <button
                type="button"
                class="tome-dev-btn"
                style={queueFilter === f ? 'border-color: var(--accent); color: var(--accent);' : ''}
                onclick={() => (queueFilter = f)}
              >
                {f}
              </button>
            {/each}
          </div>
          <div class="tome-dev-row-wrap">
            <button
              type="button"
              class="tome-dev-btn"
              disabled={openCount === 0}
              onclick={() => void copyText(formatOpenIssuesPrompt(issues), 'Copied open issues prompt')}
            >
              Copy open
            </button>
            <button
              type="button"
              class="tome-dev-btn"
              disabled={!issues.some((i) => i.status === 'resolved')}
              onclick={() => void handleClearResolved()}
            >
              Clear resolved
            </button>
          </div>
        </div>

        {#if loadingIssues && issues.length === 0}
          <div class="tome-dev-muted">Loading queued issues...</div>
        {:else if filteredIssues.length === 0}
          <div class="tome-dev-card">
            <div class="tome-dev-muted">No {queueFilter === 'all' ? '' : `${queueFilter} `}issues queued.</div>
          </div>
        {:else}
          {#each filteredIssues as issue (issue.id)}
            {@const imgSrc = attachmentSrc(issue.attachmentPath)}
            <div class="tome-dev-card">
              <div class="tome-dev-row">
                <div class="tome-dev-row-wrap">
                  <span class="tome-dev-issue-dot {issue.status}" aria-hidden="true"></span>
                  <span class="tome-dev-chip">{issue.severity}</span>
                  <span class="tome-dev-mono tome-dev-muted">{shortTime(issue.createdAt)}</span>
                </div>
                <span class="tome-dev-mono tome-dev-muted">{issue.id}</span>
              </div>

              {#if issue.target}
                <div class="tome-dev-loc">{formatTargetLabel(issue.target)}</div>
              {/if}

              <div class="tome-dev-issue-prompt">{issue.prompt}</div>

              {#if imgSrc}
                <img class="tome-dev-thumb" src={imgSrc} alt="Issue attachment" />
              {/if}

              {#if issue.resolutionNote}
                <div class="tome-dev-resolution">Resolved: {issue.resolutionNote}</div>
              {/if}

              <div class="tome-dev-row-wrap" style="justify-content: flex-end;">
                <button
                  type="button"
                  class="tome-dev-btn"
                  onclick={() => void copyText(formatIssuePrompt(issue), `Copied ${issue.id}`)}
                >
                  Copy
                </button>
                <button
                  type="button"
                  class="tome-dev-btn"
                  onclick={() => void handleToggleStatus(issue)}
                >
                  {issue.status === 'open' ? 'Resolve' : 'Reopen'}
                </button>
                <button
                  type="button"
                  class="tome-dev-btn tome-dev-btn-danger"
                  onclick={() => void handleDelete(issue.id)}
                >
                  Delete
                </button>
              </div>
            </div>
          {/each}
        {/if}
      {/if}
    </div>

    <div class="tome-dev-footer-hint">
      Alt+Shift+P pick · Alt+Shift+I toggle · Cmd/Ctrl+Enter queue
    </div>
  </aside>
{/if}
