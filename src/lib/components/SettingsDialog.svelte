<!--
  SettingsDialog component - Application settings
  Issue: tauri-explorer-npjh.1, tauri-explorer-oytv
-->
<script lang="ts">
  import { settingsStore, type IconTheme, type PaneLayoutMode } from "$lib/state/settings.svelte";
  import { ICON_THEMES } from '$lib/domain/icon-theme-options';
  import { themeStore } from "$lib/state/theme.svelte";
  import { shortcutSuffix } from "$lib/state/command-shortcut-label";
  import { isMac, isWindows } from "$lib/domain/platform";
  import { availableMaterial, toggleTranslucency } from "$lib/state/window-translucency.svelte";
  import { listInstalledTerminals } from "$lib/api/open";
  import { warmPoolShutdown } from "$lib/api/warm-pool";
  import { spawnWarmWindow } from "$lib/state/warm-window";
  import Modal from "./Modal.svelte";
  import SettingsSidebar from "./settings/SettingsSidebar.svelte";
  import SettingsGroup from "./settings/SettingsGroup.svelte";
  import SettingRow from "./settings/SettingRow.svelte";
  import TranslucencyOpacitySetting from "./settings/TranslucencyOpacitySetting.svelte";
  import SettingToggle from "./settings/SettingToggle.svelte";
  import TerminalShortcutSettings from "./settings/TerminalShortcutSettings.svelte";
  import LayoutThemeSetting from "./settings/LayoutThemeSetting.svelte";
  import ThumbnailSettings from "./settings/ThumbnailSettings.svelte";
  import GitHubReportTokenSetting from "./settings/GitHubReportTokenSetting.svelte";
  import ExperimentalSettings from "./settings/ExperimentalSettings.svelte";
  import "./settings/settings-select.css";
  import { matchesSettingsQuery } from "$lib/domain/settings-search";
  import { SETTINGS_ROWS, SETTINGS_SECTIONS, matchingSettingsSections, settingsGroups, type SettingsSectionId } from "$lib/domain/settings-rows";
  import { tick } from "svelte";
  import { pluginRegistry } from "$lib/plugins/registry.svelte";
  import LanguageModelsSettings from "./ai/LanguageModelsSettings.svelte";
  import { TEXT_SETTINGS_SEARCH_TERMS } from "$lib/domain/text-connections";
  import { pluginSettingsSections } from "$lib/plugins/settings-registry.svelte";

  interface Props {
    open: boolean;
    onClose: () => void;
  }

  let { open, onClose }: Props = $props();

  // Installed terminal emulators for the Terminal Application dropdown.
  // Probed once when the dialog first opens.
  let installedTerminals = $state<string[]>([]);
  $effect(() => {
    if (open && installedTerminals.length === 0) {
      listInstalledTerminals().then((r) => {
        if (r.ok) installedTerminals = r.data;
      });
    }
  });
  // Include any custom value the user already saved so it isn't lost from the list.
  const terminalOptions = $derived.by(() => {
    const opts = [...installedTerminals];
    const current = settingsStore.terminalApp;
    if (current && !opts.includes(current)) opts.unshift(current);
    return opts;
  });

  let searchQuery = $state("");
  let searchInputRef = $state<HTMLInputElement | null>(null);

  // Focus the search field whenever the dialog opens so the user can filter
  // settings by typing immediately. tick() waits for the Modal to mount the
  // input before focusing.
  $effect(() => {
    if (open && searchInputRef) {
      tick().then(() => searchInputRef?.focus());
    }
  });

  const query = $derived(searchQuery.toLowerCase().trim());

  function matchesSearch(...terms: string[]): boolean {
    return matchesSettingsQuery(query, ...terms);
  }

  // Row search terms and the cards they form: domain/settings-rows.
  const rows = SETTINGS_ROWS;
  const groups = $derived(settingsGroups({
    isMac, isWindows,
    translucencyAvailable: availableMaterial !== null,
    translucencyOn: settingsStore.translucency,
  }));

  // One section shows at a time; a search shows every section with a match.
  let activeSection = $state<SettingsSectionId>("ai");
  let contentRef = $state<HTMLElement | null>(null);
  const matching = $derived(matchingSettingsSections(groups, TEXT_SETTINGS_SEARCH_TERMS, matchesSearch));
  const shown = (id: SettingsSectionId): boolean => (query ? matching.includes(id) : activeSection === id);

  function showSection(id: SettingsSectionId): void {
    searchQuery = "";
    activeSection = id;
    contentRef?.scrollTo({ top: 0 });
  }

  const pluginsMatch = $derived([
    ["Plugins", "install enable disable extensions packages"],
    ...pluginRegistry.plugins.map((p) => [p.name, p.description]),
    ...pluginSettingsSections.sections.map((section) => [
      section.title,
      ...section.rows.flatMap((row) => [row.label, row.description ?? ""]),
      ...section.actions.flatMap((action) => [action.label, action.description ?? ""]),
    ]),
  ].some((terms) => matchesSearch(...terms)));

  // Escape clears the search filter before closing, so the Modal default
  // (close on Escape) is disabled and Escape is handled here instead.
  function handleKeydown(event: KeyboardEvent): void {
    if (event.key === "f" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      searchInputRef?.focus();
      searchInputRef?.select();
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      // Stop the window-level Escape handler (dialogStore.closeAll) from
      // also firing — it would close the dialog while we only clear the
      // filter on the first press.
      event.stopPropagation();
      if (searchQuery) {
        searchQuery = "";
      } else {
        onClose();
      }
    }
  }
</script>

<Modal
  {open}
  {onClose}
  overlayClass="settings-overlay"
  label="Settings"
  closeOnEscape={false}
  onkeydown={handleKeydown}
>
    <div class="settings-dialog" style:--settings-zoom={settingsStore.zoomLevel / 100}>
    <div class="settings-body">
      <SettingsSidebar
        bind:query={searchQuery}
        bind:searchInput={searchInputRef}
        sections={SETTINGS_SECTIONS.filter((section) => matching.includes(section.id))}
        active={query ? null : activeSection}
        onselect={showSection}
        {pluginsMatch}
        shortcutsMatch={matchesSearch(...rows.keyboardShortcuts)}
      />

      <div class="settings-main">
        <header class="dialog-header">
          <h2>{query ? "Search results" : SETTINGS_SECTIONS.find((section) => section.id === activeSection)?.label}</h2>
          <button class="close-btn" onclick={onClose} aria-label="Close settings">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
            </svg>
          </button>
        </header>

        <div class="dialog-content" bind:this={contentRef}>
          {#if query && matching.length === 0}
            <p class="no-matches" role="status">
              {pluginsMatch || matchesSearch(...rows.keyboardShortcuts)
                ? "No settings match here. The sidebar lists where else to look."
                : "No settings match"}
            </p>
          {/if}

          <!-- Every section stays mounted, so an unsaved AI draft survives a switch. -->
          <section class="settings-section fill" class:hidden={!shown("ai")}>
            {#if query}<h3 class="section-title">AI</h3>{/if}
            {#if open}<LanguageModelsSettings />{/if}
          </section>

          <section class="settings-section" class:hidden={!shown("appearance")}>
            {#if query}<h3 class="section-title">Appearance</h3>{/if}
            <SettingsGroup rows={groups.appearance.theme} matches={matchesSearch}>
              <SettingRow label="Theme"
                description="Choose the color theme for the app"
                hidden={!matchesSearch(...rows.theme)}>
                <select
                  class="settings-select color-theme-select"
                  value={themeStore.currentThemeId}
                  onchange={(e) => themeStore.setTheme(e.currentTarget.value)}
                >
                  {#each themeStore.availableThemes as theme (theme.id)}
                    <option value={theme.id}>{theme.name}</option>
                  {/each}
                </select>
              </SettingRow>
              <SettingRow label="Icon Theme"
                description="Choose file icon style"
                hidden={!matchesSearch(...rows.iconTheme)}>
                <select
                  class="settings-select icon-theme-select"
                  value={settingsStore.iconTheme}
                  onchange={(e) => settingsStore.update({ iconTheme: e.currentTarget.value as IconTheme })}
                >
                  {#each ICON_THEMES as pack (pack.id)}
                    <option value={pack.id}>{pack.name}</option>
                  {/each}
                </select>
              </SettingRow>
              <SettingRow label="Layout"
                description="Panel spacing, borders and rounding. Add your own CSS layouts to the layouts folder"
                hidden={!matchesSearch(...rows.layoutTheme)}>
                <LayoutThemeSetting {onClose} />
              </SettingRow>
              <SettingRow label={rows.compact[0]}
                description="Tighter bars, rows and tiles in any layout"
                hidden={!matchesSearch(...rows.compact)}>
                <SettingToggle checked={settingsStore.state.compact} onchange={() => settingsStore.update({ compact: !settingsStore.state.compact })} />
              </SettingRow>
              <SettingRow label="Premium Theme Effects"
                description="Glow, tinted hairlines and translucent panels. Off is flatter and higher contrast"
                hidden={!matchesSearch(...rows.premiumTheme)}>
                <SettingToggle checked={settingsStore.premiumTheme} onchange={() => settingsStore.update({ premiumTheme: !settingsStore.premiumTheme })} />
              </SettingRow>
              {#if availableMaterial}
                <SettingRow label={rows.translucency[0]}
                  description={isMac ? "Frosted-glass window material (applies to new windows)" : "Frosted-glass window material"}
                  hidden={!matchesSearch(...rows.translucency)}>
                  <SettingToggle checked={settingsStore.translucency} onchange={toggleTranslucency} />
                </SettingRow>
                <TranslucencyOpacitySetting applies={settingsStore.translucency} hidden={!matchesSearch(...rows.translucencyOpacity)} />
              {/if}
            </SettingsGroup>
            <SettingsGroup title="Background" rows={groups.appearance.background} matches={matchesSearch}>
              <SettingRow label="Background Opacity"
                description="Window background transparency ({settingsStore.backgroundOpacity}%)"
                hidden={!matchesSearch(...rows.backgroundOpacity)}>
                <input
                  class="range-input"
                  type="range"
                  min="20"
                  max="100"
                  step="5"
                  value={settingsStore.backgroundOpacity}
                  oninput={(e) => settingsStore.update({ backgroundOpacity: Number(e.currentTarget.value) })}
                />
              </SettingRow>
              <SettingRow label="Background Image"
                description="Custom wallpaper path (PNG, JPG, WEBP, SVG)"
                hidden={!matchesSearch(...rows.backgroundImage)}>
                <div class="wallpaper-controls">
                  <input
                    autocorrect="off" autocapitalize="none" spellcheck="false"
                    class="text-input wallpaper-input"
                    type="text"
                    value={settingsStore.backgroundImage}
                    placeholder="/path/to/image.jpg"
                    onchange={(e) => settingsStore.update({ backgroundImage: e.currentTarget.value })}
                  />
                  {#if settingsStore.backgroundImage}
                    <button class="clear-btn" onclick={() => settingsStore.update({ backgroundImage: "", backgroundBlur: 0 })} title="Clear wallpaper">✕</button>
                  {/if}
                </div>
              </SettingRow>
              {#if settingsStore.backgroundImage}
                <SettingRow label="Wallpaper Blur"
                  description="Blur the background image ({settingsStore.backgroundBlur}px)"
                  hidden={!matchesSearch(...rows.wallpaperBlur)}>
                  <input
                    class="range-input"
                    type="range"
                    min="0"
                    max="20"
                    step="1"
                    value={settingsStore.backgroundBlur}
                    oninput={(e) => settingsStore.update({ backgroundBlur: Number(e.currentTarget.value) })}
                  />
                </SettingRow>
              {/if}
            </SettingsGroup>
            <SettingsGroup title="Thumbnails" rows={groups.appearance.thumbnails} matches={matchesSearch}>
              <ThumbnailSettings matches={matchesSearch} />
            </SettingsGroup>
            <SettingsGroup title="Window" rows={groups.appearance.window} matches={matchesSearch}>
              <SettingRow label="Show Sidebar"
                description="Display bookmarks and quick access panel"
                hidden={!matchesSearch(...rows.showSidebar)}>
                <SettingToggle checked={settingsStore.showSidebar} onchange={() => settingsStore.toggleSidebar()} />
              </SettingRow>
              <SettingRow label="Show Address Bar"
                description="Show the path bar above the file list"
                hidden={!matchesSearch(...rows.addressBar)}>
                <SettingToggle checked={settingsStore.showAddressBar} onchange={() => settingsStore.toggleAddressBar()} />
              </SettingRow>
              <SettingRow label="Show Status Bar"
                description="Display file info bar at the bottom (Alt+M U)"
                hidden={!matchesSearch(...rows.statusBar)}>
                <SettingToggle checked={settingsStore.showStatusBar} onchange={() => settingsStore.toggleStatusBar()} />
              </SettingRow>
              {#if !isMac}
                <SettingRow label="Show Window Controls"
                  description="Display minimize, maximize and close buttons"
                  hidden={!matchesSearch(...rows.windowControls)}>
                  <SettingToggle checked={settingsStore.showWindowControls} onchange={() => settingsStore.toggleWindowControls()} />
                </SettingRow>
              {/if}
              {#if isMac}
                <SettingRow label="Integrated Title Bar"
                  description="Show tabs in the title bar alongside window controls (requires restart)"
                  hidden={!matchesSearch(...rows.integratedTitleBar)}>
                  <SettingToggle checked={settingsStore.integratedTitleBar} onchange={() => settingsStore.update({ integratedTitleBar: !settingsStore.integratedTitleBar })} />
                </SettingRow>
              {/if}
            </SettingsGroup>
          </section>

          <section class="settings-section" class:hidden={!shown("navBar")}>
            {#if query}<h3 class="section-title">Navigation Bar</h3>{/if}
            <SettingsGroup rows={groups.navBar.buttons} matches={matchesSearch}>
              <SettingRow label="Back"
                description="Show the back navigation button"
                hidden={!matchesSearch(...rows.navBack)}>
                <SettingToggle checked={settingsStore.navBarButtons.back} onchange={() => settingsStore.toggleNavButton("back")} />
              </SettingRow>
              <SettingRow label="Forward"
                description="Show the forward navigation button"
                hidden={!matchesSearch(...rows.navForward)}>
                <SettingToggle checked={settingsStore.navBarButtons.forward} onchange={() => settingsStore.toggleNavButton("forward")} />
              </SettingRow>
              <SettingRow label="Up"
                description="Show the go-up-one-level button"
                hidden={!matchesSearch(...rows.navUp)}>
                <SettingToggle checked={settingsStore.navBarButtons.up} onchange={() => settingsStore.toggleNavButton("up")} />
              </SettingRow>
              <SettingRow label="Refresh"
                description="Show the refresh/reload button"
                hidden={!matchesSearch(...rows.navRefresh)}>
                <SettingToggle checked={settingsStore.navBarButtons.refresh} onchange={() => settingsStore.toggleNavButton("refresh")} />
              </SettingRow>
            </SettingsGroup>
          </section>

          <section class="settings-section" class:hidden={!shown("behavior")}>
            {#if query}<h3 class="section-title">Behavior</h3>{/if}
            <SettingsGroup title="Files" rows={groups.behavior.files} matches={matchesSearch}>
              <SettingRow label="Show Hidden Files"
                description={`Show files and folders starting with a dot${shortcutSuffix("view.toggleHidden")}`}
                hidden={!matchesSearch(...rows.showHidden)}>
                <SettingToggle checked={settingsStore.showHidden} onchange={() => settingsStore.toggleHidden()} />
              </SettingRow>
              <SettingRow label="Show Manually Hidden Items"
                description="Show items hidden with the right-click Hide action, dimmed"
                hidden={!matchesSearch(...rows.showManuallyHidden)}>
                <SettingToggle checked={settingsStore.showManuallyHidden} onchange={() => settingsStore.toggleShowManuallyHidden()} />
              </SettingRow>
              <SettingRow label="Confirm before deleting"
                description="Show confirmation dialog when moving files to trash"
                hidden={!matchesSearch(...rows.confirmDelete)}>
                <SettingToggle checked={settingsStore.confirmDelete} onchange={() => settingsStore.toggleConfirmDelete()} />
              </SettingRow>
              <SettingRow label="Use OS Recent Files for Date Opened"
                description="Also count files opened in other applications (Linux only). Read-only and local"
                hidden={!matchesSearch(...rows.osRecentSources)}>
                <SettingToggle
                  class="os-recent-sources-toggle"
                  checked={settingsStore.osRecentSources}
                  onchange={() => settingsStore.update({ osRecentSources: !settingsStore.osRecentSources })}
                />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup title="Navigation" rows={groups.behavior.navigation} matches={matchesSearch}>
              <SettingRow label="Folder Peek"
                description="Expand folders in place with a caret. List view flows into sideways columns"
                hidden={!matchesSearch(...rows.folderPeek)}>
                <SettingToggle
                  class="folder-peek-toggle"
                  checked={settingsStore.folderPeek}
                  onchange={() => settingsStore.update({ folderPeek: !settingsStore.folderPeek })}
                />
              </SettingRow>
              <SettingRow label="Show Folder Peek Carets"
                description="When off, a single click on a folder expands or collapses it"
                hidden={!matchesSearch(...rows.folderPeekCarets)}>
                <SettingToggle
                  class="folder-peek-carets-toggle"
                  checked={settingsStore.folderPeekCarets}
                  onchange={() => settingsStore.update({ folderPeekCarets: !settingsStore.folderPeekCarets })}
                />
              </SettingRow>
              <SettingRow label="Yazi-style Navigation"
                description="Left and right arrows go up and into folders in Details view (and List view when Folder Peek is off)"
                hidden={!matchesSearch(...rows.yaziNavigation)}>
                <SettingToggle checked={settingsStore.yaziNavigation} onchange={() => settingsStore.update({ yaziNavigation: !settingsStore.yaziNavigation })} />
              </SettingRow>
              <SettingRow label="Auto-Enter Single Subfolder"
                description="Skip through folders that contain only one subfolder"
                hidden={!matchesSearch(...rows.autoEnterSingleSubdir)}>
                <SettingToggle checked={settingsStore.autoEnterSingleSubdir} onchange={() => settingsStore.update({ autoEnterSingleSubdir: !settingsStore.autoEnterSingleSubdir })} />
              </SettingRow>
              <SettingRow label="Hide Empty Folders in Miller View"
                description="Hide folders with nothing visible inside from Miller columns"
                hidden={!matchesSearch(...rows.millerHideEmpty)}>
                <SettingToggle checked={settingsStore.millerHideEmpty} onchange={() => settingsStore.toggleMillerHideEmpty()} />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup title="Sidebar" rows={groups.behavior.sidebar} matches={matchesSearch}>
              <SettingRow label="Recent Items in Sidebar"
                description="Number of recent locations to show (0 to hide)"
                hidden={!matchesSearch(...rows.recentItems)}>
                <input
                  type="number"
                  class="setting-number"
                  min="0"
                  max="20"
                  value={settingsStore.recentItemsCount}
                  onchange={(e) => settingsStore.setRecentItemsCount(parseInt((e.target as HTMLInputElement).value) || 0)}
                />
              </SettingRow>
              <SettingRow label="Recycle Bin in Sidebar"
                description="Show a shortcut to the system recycle bin below Bookmarks"
                hidden={!matchesSearch(...rows.recycleBin)}>
                <SettingToggle
                  data-testid="setting-show-recycle-bin"
                  checked={settingsStore.showRecycleBin}
                  onchange={() => settingsStore.toggleRecycleBin()}
                />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup title="Panes and windows" rows={groups.behavior.windows} matches={matchesSearch}>
              <SettingRow label="New Pane Layout"
                description="Where the New Pane command places panes. Dwindle splits the longer axis"
                hidden={!matchesSearch(...rows.defaultPaneLayout)}>
                <select
                  class="settings-select"
                  value={settingsStore.defaultPaneLayout}
                  onchange={(e) => settingsStore.setDefaultPaneLayout(e.currentTarget.value as PaneLayoutMode)}
                >
                  <option value="dwindle">Dwindle</option>
                  <option value="right">Split Right</option>
                  <option value="down">Split Down</option>
                </select>
              </SettingRow>
              <SettingRow label="Pre-warm New Windows"
                description={`Keep a hidden window ready so a new window${shortcutSuffix("window.newWindow")} opens near-instantly. Uses extra memory`}
                hidden={!matchesSearch(...rows.warmWindow)}>
                <SettingToggle
                  checked={settingsStore.warmWindow}
                  onchange={() => {
                    const enabled = !settingsStore.warmWindow;
                    settingsStore.update({ warmWindow: enabled });
                    // Apply immediately: prime the pool on enable; close the
                    // parked hidden window on disable (otherwise it lingers,
                    // unclaimable, until the app exits).
                    if (enabled) void spawnWarmWindow();
                    else void warmPoolShutdown().catch(() => {});
                  }}
                />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup title="Git" rows={groups.behavior.git} matches={matchesSearch}>
              <SettingRow label="Git Status Indicators"
                description="Mark modified and untracked files in git repositories"
                hidden={!matchesSearch(...rows.gitStatus)}>
                <SettingToggle checked={settingsStore.showGitStatus} onchange={() => settingsStore.toggleGitStatus()} />
              </SettingRow>
              <SettingRow label="Git Repo Root in Tab Title"
                description="Name tabs after the repository's root folder"
                hidden={!matchesSearch(...rows.tabTitleGitRoot)}>
                <SettingToggle checked={settingsStore.tabTitleGitRoot} onchange={() => settingsStore.update({ tabTitleGitRoot: !settingsStore.tabTitleGitRoot })} />
              </SettingRow>
              <SettingRow label="F5 Syncs Local Branches"
                description="In the git graph, F5 also fetches and fast-forwards local branches behind their upstream. Diverged branches are never touched"
                hidden={!matchesSearch(...rows.f5SyncsLocalBranches)}>
                <SettingToggle
                  data-testid="setting-f5-syncs-local-branches"
                  checked={settingsStore.f5SyncsLocalBranches}
                  onchange={() => settingsStore.toggleF5SyncsLocalBranches()}
                />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup title="Preview" rows={groups.behavior.preview} matches={matchesSearch}>
              <SettingRow label="Preview Font Size"
                description="Font size for text, code and markdown previews ({settingsStore.previewFontSize}px)"
                hidden={!matchesSearch(...rows.previewFontSize)}>
                <input
                  class="range-input"
                  type="range"
                  min="8"
                  max="24"
                  step="1"
                  value={settingsStore.previewFontSize}
                  oninput={(e) => settingsStore.setPreviewFontSize(Number(e.currentTarget.value))}
                />
              </SettingRow>
              <SettingRow label="Preview Info"
                description="Show the name, type, size and modified date in the preview pane"
                hidden={!matchesSearch(...rows.showPreviewInfo)}>
                <SettingToggle
                  data-testid="setting-show-preview-info"
                  checked={settingsStore.showPreviewInfo}
                  onchange={() => settingsStore.togglePreviewInfo()}
                />
              </SettingRow>
              <SettingRow label="FFmpeg Path"
                description="For video and audio thumbnails. Leave empty to auto-detect"
                hidden={!matchesSearch(...rows.ffmpegPath)}>
                <input
                  autocorrect="off" autocapitalize="none" spellcheck="false"
                  class="text-input"
                  type="text"
                  value={settingsStore.ffmpegPath}
                  placeholder="e.g. C:\\ffmpeg\\bin\\ffmpeg.exe"
                  onchange={(e) => settingsStore.update({ ffmpegPath: e.currentTarget.value })}
                />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup title="Application" rows={groups.behavior.app} matches={matchesSearch}>
              <SettingRow label="Install Updates Automatically"
                description="Download new versions in the background. When off, or when a package manager owns the install, you are only notified"
                hidden={!matchesSearch(...rows.autoUpdate)}>
                <SettingToggle data-testid="auto-update-toggle" checked={settingsStore.autoUpdate} onchange={() => settingsStore.update({ autoUpdate: !settingsStore.autoUpdate })} />
              </SettingRow>
              <SettingRow label="Terminal Application"
                description="Choose an installed terminal (Auto-detect picks the first available)"
                hidden={!matchesSearch(...rows.terminalApp)}>
                <select
                  class="settings-select"
                  value={settingsStore.terminalApp}
                  onchange={(e) => settingsStore.update({ terminalApp: e.currentTarget.value })}
                >
                  <option value="">Auto-detect</option>
                  {#each terminalOptions as term}
                    <option value={term}>{term}</option>
                  {/each}
                </select>
              </SettingRow>
              <SettingRow label="QuickOpen Debug Scores"
                description={`Show how results are ranked in Quick Open${shortcutSuffix("general.openQuickOpen")}`}
                hidden={!matchesSearch(...rows.quickOpenDebug)}>
                <SettingToggle checked={settingsStore.quickOpenDebug} onchange={() => settingsStore.toggleQuickOpenDebug()} />
              </SettingRow>
            </SettingsGroup>
          </section>

          <section class="settings-section" class:hidden={!shown("terminal")}>
            {#if query}<h3 class="section-title">Terminal</h3>{/if}
            <SettingsGroup rows={groups.terminal.follow} matches={matchesSearch}>
              <SettingRow label="Terminal Follows Explorer"
                description="Change the embedded terminal's folder when the active pane navigates (waits for a running command)"
                hidden={!matchesSearch(...rows.terminalFollowsExplorer)}>
                <SettingToggle checked={settingsStore.terminalFollowsExplorer} onchange={() => settingsStore.toggleTerminalFollowsExplorer()} />
              </SettingRow>
              <SettingRow label="Explorer Follows Terminal"
                description="Navigate the active pane when the terminal's shell changes directory (OSC 7)"
                hidden={!matchesSearch(...rows.explorerFollowsTerminal)}>
                <SettingToggle checked={settingsStore.explorerFollowsTerminal} onchange={() => settingsStore.toggleExplorerFollowsTerminal()} />
              </SettingRow>
            </SettingsGroup>
            <SettingsGroup rows={groups.terminal.shortcuts} matches={matchesSearch}>
              <TerminalShortcutSettings {open} hidden={!matchesSearch(...rows.terminalShortcuts)} />
            </SettingsGroup>
          </section>

          <section class="settings-section" class:hidden={!shown("experimental")}>
            {#if query}<h3 class="section-title">Experimental</h3>{/if}
            <SettingsGroup rows={groups.experimental.features} matches={matchesSearch}>
              <ExperimentalSettings matches={matchesSearch} />
            </SettingsGroup>
          </section>

          <section class="settings-section" class:hidden={!shown("issueReports")}>
            {#if query}<h3 class="section-title">Issue Reports</h3>{/if}
            <SettingsGroup rows={groups.issueReports.token} matches={matchesSearch}>
              {#if open}<GitHubReportTokenSetting hidden={!matchesSearch(...rows.githubReportToken)} />{/if}
            </SettingsGroup>
          </section>
        </div>
      </div>
    </div>
    </div>
</Modal>

<style>
  .settings-dialog {
    width: 900px;
    max-width: calc(90vw / var(--settings-zoom, 1));
    /* One height for every section, so switching never moves the dialog. */
    height: min(710px, calc(85vh / var(--settings-zoom, 1)));
    container-type: inline-size;
    overflow: hidden;
    background: var(--background-solid);
    border: 1px solid var(--surface-stroke);
    border-radius: var(--radius-lg);
    box-shadow: 0 25px 50px -12px rgba(0, 0, 0, 0.25);
    animation: modal-card-in 150ms cubic-bezier(0, 0, 0, 1);
  }

  @media (prefers-reduced-motion: reduce) { .settings-dialog { animation: none; } }

  .settings-body {
    display: flex;
    height: 100%;
  }

  .settings-main {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .dialog-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 14px 8px 24px;
  }

  .dialog-header h2 {
    font-size: 18px;
    font-weight: 600;
    color: var(--text-primary);
    margin: 0;
  }

  .close-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    background: transparent;
    border: none;
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    cursor: pointer;
  }

  .close-btn:hover {
    background: var(--subtle-fill-secondary);
    color: var(--text-primary);
  }

  .dialog-content {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    padding: 4px 24px 0;
  }

  .settings-section {
    flex: none;
    padding-bottom: 24px;
  }

  /* The AI form's save bar sits at the pane's bottom edge. */
  .settings-section.fill {
    flex: 1 0 auto;
    display: flex;
    flex-direction: column;
    padding-bottom: 0;
  }

  .section-title {
    margin: 0 0 10px;
    font-size: 15px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .no-matches {
    margin: 24px 0;
    font-size: 13px;
    color: var(--text-secondary);
    text-align: center;
  }

  .hidden {
    display: none !important;
  }

  .setting-number {
    width: 60px;
    padding: 4px 8px;
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    background: var(--control-fill);
    font-family: inherit;
    font-size: 13px;
    color: var(--text-primary);
    text-align: center;
  }

  .text-input {
    padding: 6px 12px;
    width: 160px;
    background: var(--control-fill);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    font-family: inherit;
    font-size: 13px;
    color: var(--text-primary);
    outline: none;
    transition: border-color var(--transition-fast);
  }

  .text-input:hover {
    background: var(--control-fill-secondary);
  }

  .text-input:focus {
    border-color: var(--accent);
  }

  .text-input::placeholder {
    color: var(--text-tertiary);
  }

  .wallpaper-controls {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .wallpaper-input {
    width: 200px;
    font-size: 12px;
  }

  .clear-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    background: var(--control-fill);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    cursor: pointer;
    font-size: 12px;
  }

  .clear-btn:hover {
    background: var(--system-critical);
    color: white;
    border-color: var(--system-critical);
  }

  .range-input {
    width: 140px;
    accent-color: var(--accent);
    cursor: pointer;
  }

  /* Narrow windows: the sidebar becomes a strip above the settings. */
  @container (max-width: 640px) {
    .settings-body { flex-direction: column; }
    .dialog-header { padding: 10px 10px 6px 16px; }
    .dialog-content { padding-inline: 16px; }
  }
</style>
