<!--
  LanguageModelsSettings — Settings → AI: the shared text connection's switch,
  its profiles as an expandable list, and a Save/Discard bar that shows only
  while the draft has unsaved changes.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { createTextSettingsController } from "$lib/state/text-connections";
  import { TRANSPORT_LABELS, isHttpProfile, type TextConfiguration } from "$lib/domain/text-connections";
  import TextProfileEditor from "./TextProfileEditor.svelte";
  import "../settings/settings-select.css";
  import "../settings/settings-button.css";
  import "../settings/settings-form.css";
  const controller = createTextSettingsController();
  let replacementKey = $state("");
  const profile = $derived($controller.draft?.profiles.find(p => p.id === $controller.selectedProfileId));
  const http = $derived(profile && isHttpProfile(profile) ? profile : null);
  // The open profile is the controller's selection; collapsing it only hides its form.
  let expanded = $state(true);
  const isDefault = $derived(!!profile && profile.id === $controller.draft?.defaultProfileId);
  const testable = $derived(!$controller.dirty && !$controller.saving && !$controller.conflict && !$controller.pending);
  onMount(() => { void controller.start(); return () => controller.dispose(); });
  async function replaceKey() { const key = replacementKey; if (await controller.credential(profile!.id, key)) replacementKey = ""; }
  function toggleProfile(id: string) {
    if (id === $controller.selectedProfileId) { expanded = !expanded; return; }
    replacementKey = ""; expanded = true; controller.selectProfile(id);
  }
</script>
<div class="language-models" aria-busy={$controller.loading || $controller.saving}>
  {#if $controller.loading}<p role="status" class="settings-help">Loading language model settings…</p>
  {:else if $controller.draft}
    <label class="settings-switch-row card enable">
      <span class="text">Enable language models<span class="settings-help" aria-hidden="true">Lets plugins use one shared text connection. Image connections are separate</span></span>
      <input type="checkbox" class="settings-switch" aria-label="Enable language models" checked={$controller.draft.enabled} disabled={$controller.saving} onchange={e => controller.edit(draft => ({ ...draft, enabled: e.currentTarget.checked }) as TextConfiguration)} />
    </label>
    <div class="list-header">
      <h4>Profiles</h4>
      <button class="settings-button" disabled={$controller.saving || $controller.draft.profiles.length >= 32} onclick={() => { replacementKey = ""; expanded = true; controller.addProfile(); }}>Add profile</button>
    </div>
    <div class="card profiles">
      {#each $controller.draft.profiles as item (item.id)}
        {@const open = expanded && item.id === profile?.id}
        <div class="profile" data-profile-id={item.id}>
          <button class="settings-button profile-header" aria-expanded={open} disabled={$controller.saving} onclick={() => toggleProfile(item.id)}>
            <svg class:open width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true"><path d="M4.5 3l3 3-3 3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
            <span class="text">
              <span class="name">{item.name || "Unnamed profile"}{#if item.id === $controller.draft.defaultProfileId}<span class="badge">Default</span>{/if}</span>
              <span class="settings-help">{TRANSPORT_LABELS[item.transport]}</span>
            </span>
          </button>
          {#if open}
            <div class="profile-body settings-form">
              <TextProfileEditor profile={item} disabled={$controller.saving} onchange={controller.updateProfile} />
              {#if http}
                <fieldset class="settings-fields key" aria-label="API key" disabled={$controller.saving || $controller.dirty || $controller.conflict}>
                  <label class="settings-field">Replacement API key <input autocorrect="off" autocapitalize="none" spellcheck="false" class="settings-input" type="password" autocomplete="new-password" bind:value={replacementKey} placeholder="Enter a new key to store securely" /></label>
                  <p class="settings-help">{http.hasCredential ? "Credential present" : "No credential available"}. Saved keys are never shown again.</p>
                  <div class="settings-actions"><button class="settings-button" disabled={!replacementKey.trim()} onclick={replaceKey}>Replace API key</button><button class="settings-button danger" disabled={http.credential.kind === "none"} onclick={() => { replacementKey = ""; void controller.credential(http.id, null); }}>Clear credential</button></div>
                </fieldset>
              {/if}
              <div class="settings-actions profile-actions">
                <button class="settings-button" disabled={!testable} onclick={() => controller.run("check")}>Check connection</button>
                <button class="settings-button" disabled={!testable} onclick={() => controller.run("test")}>Test generation</button>
                {#if $controller.pending === "test"}<button class="settings-button" onclick={controller.cancel}>Cancel test</button>{/if}
                <span class="spacer"></span>
                {#if !isDefault}<button class="settings-button" disabled={$controller.saving} onclick={() => controller.edit(draft => ({ ...draft, defaultProfileId: item.id }))}>Make default</button>{/if}
                <button class="settings-button danger" disabled={$controller.saving || ($controller.draft.enabled && isDefault)} title={$controller.draft.enabled && isDefault ? "Make another profile the default, or turn language models off, to delete this one" : undefined} onclick={() => { replacementKey = ""; controller.deleteProfile(item.id); }}>Delete profile</button>
              </div>
              <p class="settings-help" role="status">
                {#if $controller.pending}{$controller.pending === "check" ? "Checking locally…" : "Testing generation…"}
                {:else if $controller.dirty}Save to check or test this profile.
                {:else}Check runs locally. Test sends a minimal request, which may incur a charge.{/if}
              </p>
            </div>
          {/if}
        </div>
      {:else}<p class="settings-help empty">Add a profile to configure a language model.</p>{/each}
    </div>
  {:else}<div class="settings-actions"><button class="settings-button" onclick={() => controller.reload()}>Retry loading</button></div>{/if}
  {#if $controller.conflict}<p role="alert" class="message">Another window changed these settings. Your edits are kept here, but discard them to load the new settings before saving.</p>
  {:else if $controller.error}<p role="alert" class="message error">{$controller.error}</p>{/if}
  {#if $controller.status}<p role="status" class="message">{$controller.status}</p>{/if}
  <div class="end"></div>
  {#if $controller.dirty}
    <div class="save-bar" role="group" aria-label="Unsaved changes">
      <span class="dot" aria-hidden="true"></span><span class="text">Unsaved changes</span>
      <button class="settings-button" disabled={$controller.saving} onclick={() => { replacementKey = ""; void controller.reload(); }}>Discard</button>
      <button class="settings-button primary" disabled={$controller.saving || $controller.conflict} onclick={() => controller.save()}>{$controller.saving ? "Saving…" : "Save"}</button>
    </div>
  {/if}
</div>
<style>
  .language-models { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .card { border: 1px solid var(--divider); border-radius: var(--radius-md, 8px); background: var(--control-fill-tertiary, transparent); }
  .enable { padding: 11px 16px; font-size: 13px; }
  .text { flex: 1; display: grid; gap: 2px; min-width: 0; overflow-wrap: anywhere; }
  .settings-help { font-weight: 400; }
  .list-header { display: flex; align-items: center; justify-content: space-between; margin: 18px 0 8px; }
  h4 { margin: 0; color: var(--text-secondary); font-size: 13px; font-weight: 600; }
  .profile + .profile { border-top: 1px solid var(--divider); }
  .profile-header { width: 100%; justify-content: flex-start; gap: 12px; padding: 10px 16px; border-color: transparent; background: transparent; text-align: left; white-space: normal; }
  .profile-header svg { flex: none; color: var(--text-secondary); }
  .profile-header svg.open { transform: rotate(90deg); }
  .badge { margin-left: 8px; padding: 1px 6px; border-radius: 4px; background: color-mix(in srgb, var(--accent) 18%, transparent); color: var(--text-primary); font-size: 11px; font-weight: 600; }
  .profile-body { padding: 4px 16px 16px 41px; }
  .key { padding-top: 14px; border-top: 1px solid var(--divider); }
  .profile-actions { padding-top: 2px; }
  .spacer { flex: 1; }
  .empty { padding: 14px 16px; }
  .message { margin: 12px 0 0; color: var(--text-primary); font-size: 13px; overflow-wrap: anywhere; }
  .message.error { color: var(--system-critical-text, var(--system-critical)); }
  /* Bleeds over the pane's padding to its edges and rides its bottom edge. */
  .save-bar { position: sticky; bottom: 0; z-index: 1; display: flex; align-items: center; gap: 8px; margin: 0 -24px; padding: 10px 16px 10px 24px; border-top: 1px solid var(--divider); background: color-mix(in srgb, var(--text-primary) 8%, var(--background-solid)); color: var(--text-primary); font-size: 13px; }
  .end { flex: 1 0 24px; }
  .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--accent); }
  @container (max-width: 640px) {
    .profile-body { padding-left: 16px; }
    .save-bar { margin-inline: -16px; padding-left: 16px; }
  }
</style>
