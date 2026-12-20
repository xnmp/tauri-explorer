<!--
  Toast notification overlay - displays stacked notifications
  Extracted from FileList.svelte
-->
<script lang="ts">
  import { toastStore } from "$lib/state/toast.svelte";
  import { clipboardImageProgress } from "$lib/state/clipboard-image-progress.svelte";
  import { basename } from "$lib/domain/path";
  import { openExternalUrl } from "$lib/api/crash";

  function openLink(event: MouseEvent, url: string): void {
    event.preventDefault();
    void openExternalUrl(url);
  }
</script>

{#if toastStore.toasts.length > 0 || clipboardImageProgress.pending.length > 0}
  <div class="toast-container">
    {#each clipboardImageProgress.pending as operation (operation.id)}
      <div class="toast progress image-paste" role="status">
        <span>Pasting clipboard image into {basename(operation.directory) || operation.directory}…</span>
        <span class="destination" title={operation.directory}>{operation.directory}</span>
        <div class="image-paste-bar" role="progressbar" aria-label="Pasting clipboard image" aria-valuemin="0" aria-valuemax="100"></div>
      </div>
    {/each}
    {#each toastStore.toasts as toast (toast.id)}
      <div class="toast {toast.type}" class:cut={toast.isCut} role={toast.type === "error" ? "alert" : "status"}>
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
          {#if toast.type === "clipboard" && toast.isCut}
            <path d="M6 3L3 6L6 9M10 3L13 6L10 9M4 6H12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
          {:else if toast.type === "clipboard"}
            <path d="M4 4H12M4 4V12C4 12.5523 4.44772 13 5 13H11C11.5523 13 12 12.5523 12 12V4M4 4L5 2H11L12 4M7 7V10M9 7V10" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>
          {:else if toast.type === "error"}
            <circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25"/>
            <path d="M8 5V8.5M8 11V10.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
          {:else if toast.type === "progress"}
            <!-- An in-flight indicator must not wear the success checkmark the
                 default branch draws: a spinning arc reads as "still working". -->
            <circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25" opacity="0.25"/>
            <path class="spinner-arc" d="M8 1.5A6.5 6.5 0 0 1 14.5 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
          {:else if toast.action}
            <!-- A notice that offers a way forward explains, it does not
                 confirm: an info mark, not the success checkmark. -->
            <circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25"/>
            <path d="M8 7.25V11M8 5V5.25" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
          {:else}
            <circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25"/>
            <path d="M5.5 8L7 9.5L10.5 6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
          {/if}
        </svg>
        <span>{toast.message}{#if toast.type === "clipboard"} — Ctrl+V to paste{/if}</span>
        {#if toast.link}
          <a href={toast.link.url} onclick={(event) => openLink(event, toast.link!.url)}>
            {toast.link.label}
          </a>
        {/if}
        {#if toast.action}
          {@const action = toast.action}
          <button type="button" class="toast-action" onclick={() => { toastStore.dismiss(toast.id); action.run(); }}>
            {action.label}
          </button>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  /* Fixed, not absolute (#417): the overlay is mounted once at the app root
     and must overlay whatever the panes show (file list, git graph, …). */
  .toast-container {
    position: fixed;
    bottom: 16px;
    right: 16px;
    z-index: var(--z-toast);
    display: flex;
    flex-direction: column-reverse;
    gap: 8px;
  }

  .toast {
    display: flex;
    align-items: center;
    gap: var(--spacing-sm);
    /* Notifications must remain legible over any pane or vibrancy backdrop. */
    background: var(--background-solid);
    border: 1px solid var(--surface-stroke);
    border-radius: var(--radius-pill);
    font-size: var(--font-size-caption);
    padding: var(--spacing-sm) var(--spacing-lg);
    box-shadow: var(--shadow-tooltip);
    animation: toastIn 200ms cubic-bezier(0, 0, 0, 1);
  }

  @keyframes toastIn {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  .toast.clipboard {
    color: var(--accent-text, var(--accent));
  }

  .toast.progress {
    color: var(--text-secondary);
    /* Progress feedback must be visible immediately. WebKit can leave an
       entrance animation at its zero-opacity first frame under heavy load,
       hiding the only indication that a slow operation was accepted. */
    animation: none;
  }

  .spinner-arc {
    transform-origin: 8px 8px;
    animation: toastSpin 900ms linear infinite;
  }

  .image-paste {
    align-items: stretch;
    flex-direction: column;
    gap: 6px;
    width: min(320px, calc(100vw - 64px));
    border-radius: var(--radius-md);
  }

  .destination {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--font-size-caption);
  }

  .image-paste-bar {
    height: 5px;
    border-radius: var(--radius-pill);
    background: repeating-linear-gradient(110deg, var(--accent) 0 14px, var(--surface-stroke) 14px 28px);
    background-size: 30px 100%;
    animation: imagePasteProgress 1s linear infinite;
  }

  @keyframes imagePasteProgress {
    to { background-position: 30px 0; }
  }

  @keyframes toastSpin {
    to { transform: rotate(360deg); }
  }

  /* Respect a reduced-motion preference: the arc still reads as "in progress"
     against the faint full circle without rotating. */
  @media (prefers-reduced-motion: reduce) {
    .spinner-arc { animation: none; }
    .image-paste-bar { animation: none; }
  }

  .toast.clipboard.cut {
    color: var(--system-caution-text, var(--system-caution));
  }

  .toast.error {
    border-color: rgba(196, 43, 28, 0.2);
    color: var(--system-critical-text, var(--system-critical));
  }

  .toast.success {
    border-color: rgba(15, 123, 15, 0.2);
    color: var(--system-success-text, var(--system-success));
  }

  .toast-action {
    /* Sits in the pill's right padding so the pill keeps its height. */
    margin: -3px -8px -3px 2px;
    padding: 3px 10px;
    border: none;
    border-radius: var(--radius-pill);
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    color: var(--accent-text, var(--accent));
    font: inherit;
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }

  .toast-action:hover {
    background: color-mix(in srgb, var(--accent) 22%, transparent);
  }

  .toast-action:focus-visible {
    outline: 2px solid var(--focus-stroke-outer);
    outline-offset: 1px;
  }

  .toast a {
    color: inherit;
    font-weight: 600;
    text-decoration: underline;
  }
</style>
