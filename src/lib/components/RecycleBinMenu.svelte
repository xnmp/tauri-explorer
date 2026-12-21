<!--
  RecycleBinMenu - the sidebar Recycle Bin item's context menu (#2234):
  Empty Recycle Bin… lists the Trash and opens the active pane's
  permanent-delete dialog for all of it (`emptyTrash`).
-->
<script lang="ts">
  let { position, onclose }: { position: { x: number; y: number }; onclose: () => void } = $props();

  async function empty() {
    onclose();
    await (await import("$lib/state/trash-location")).emptyTrash();
  }
</script>

{#await import("./SidebarSectionMenu.svelte") then { default: SidebarSectionMenu }}
  <SidebarSectionMenu {position} label="Recycle Bin" {onclose}>
    <button class="section-menu-item" role="menuitem" onclick={empty}>Empty Recycle Bin…</button>
  </SidebarSectionMenu>
{/await}
