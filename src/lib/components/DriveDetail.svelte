<!--
  DriveDetail - the trailing note on a sidebar drive row: its detail text
  ("Not mounted", a provider note), or a spinner and "Mounting…" while the
  row's mount runs (#2232, `state/drive-opening.ts` `isMounting`).
-->
<script lang="ts">
  let { mounting, text }: { mounting: boolean; text?: string | null } = $props();
</script>

{#if mounting}
  <span class="drive-detail mounting" role="status">
    <svg width="12" height="12" viewBox="0 0 16 16" fill="none" class="mount-spinner" aria-hidden="true">
      <circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.5" opacity="0.25"/>
      <path d="M8 2A6 6 0 0 1 14 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
    </svg>
    Mounting…
  </span>
{:else if text}
  <span class="drive-detail">{text}</span>
{/if}

<style>
  .drive-detail {
    flex-shrink: 0;
    font-size: 11px;
    color: var(--text-tertiary);
    letter-spacing: var(--letter-spacing-wide);
  }

  .drive-detail.mounting {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .mount-spinner {
    animation: mount-spin 0.9s linear infinite;
  }

  @keyframes mount-spin {
    to { transform: rotate(360deg); }
  }

  @media (prefers-reduced-motion: reduce) {
    .mount-spinner { animation-duration: 2.5s; }
  }
</style>
