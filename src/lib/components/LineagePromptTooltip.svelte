<script lang="ts">
  import { tick } from "svelte";
  import { fixedMenuPosition, getZoomFactor, probeSingleScaleFixedOffset } from "$lib/domain/zoom";

  let { surface, directory, loadPrompt }: {
    surface: HTMLElement | null;
    directory: string;
    loadPrompt(path: string, signal: AbortSignal): Promise<string | null>;
  } = $props();

  let content = $state<{ name: string; prompt: string } | null>(null);
  let position = $state<{ x: number; y: number } | null>(null);
  let bubble = $state<HTMLElement>();

  $effect(() => {
    if (!surface) return;
    const node: HTMLElement = surface;
    const currentDirectory = directory;

    let anchor: HTMLElement | null = null;
    let request: AbortController | null = null;
    let observer: MutationObserver | null = null;
    let showTimer: ReturnType<typeof setTimeout>;
    let hideTimer: ReturnType<typeof setTimeout>;

    function close() {
      clearTimeout(showTimer);
      clearTimeout(hideTimer);
      request?.abort();
      observer?.disconnect();
      observer = null;
      request = null;
      anchor = null;
      content = null;
      position = null;
    }

    async function show(target: HTMLElement, x: number, y: number) {
      const path = target.dataset.lineagePromptPath;
      const revision = target.dataset.lineagePromptRevision;
      const stillHere = () => node.contains(target) && target.dataset.lineagePromptPath === path
        && target.dataset.lineagePromptRevision === revision;
      if (!path || !stillHere()) return;
      const own = request = new AbortController();
      let prompt: string | null = null;
      try { prompt = await loadPrompt(path, own.signal); }
      catch { /* An older or temporarily unavailable provider can still supply a preview. */ }
      if (own.signal.aborted || directory !== currentDirectory || !stillHere()) return;
      prompt = prompt === null ? target.dataset.lineagePromptPreview ?? null : prompt;
      if (!prompt?.trim()) return;
      observer = new MutationObserver(() => { if (!stillHere()) close(); });
      observer.observe(node, { subtree: true, childList: true, attributes: true,
        attributeFilter: ["data-lineage-prompt-path", "data-lineage-prompt-revision"] });
      content = { name: target.dataset.lineagePromptName ?? "", prompt };
      await tick();
      if (own.signal.aborted || !bubble || !stillHere()) return;
      position = fixedMenuPosition({ x, y: y + 12 }, { width: window.innerWidth, height: window.innerHeight },
        { width: bubble.offsetWidth, height: bubble.offsetHeight }, getZoomFactor(), probeSingleScaleFixedOffset(bubble));
    }

    function enter(event: PointerEvent) {
      if (event.pointerType === "touch" || event.buttons !== 0 || !(event.target instanceof Element)) return;
      const target = event.target.closest<HTMLElement>("[data-lineage-prompt-path]");
      if (target === anchor) { clearTimeout(hideTimer); return; }
      if (!target) return;
      close();
      anchor = target;
      showTimer = setTimeout(() => void show(target, event.clientX, event.clientY), 300);
    }

    function scheduleClose() {
      clearTimeout(hideTimer);
      hideTimer = setTimeout(close, 180);
    }

    function leave(event: PointerEvent) {
      if (!anchor || !(event.target instanceof Node) || !anchor.contains(event.target)) return;
      if (event.relatedTarget instanceof Node && anchor.contains(event.relatedTarget)) return;
      if (!content) close();
      else scheduleClose();
    }

    const keydown = (event: KeyboardEvent) => { if (event.key === "Escape") close(); };
    const pointerdown = (event: PointerEvent) => { if (!(event.target instanceof Node && bubble?.contains(event.target))) close(); };
    const scroll = (event: Event) => { if (event.target !== bubble) close(); };
    const hold = () => clearTimeout(hideTimer);

    node.addEventListener("pointerover", enter);
    node.addEventListener("pointerout", leave);
    window.addEventListener("pointerdown", pointerdown, true);
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("keydown", keydown, true);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    $effect(() => {
      const element = bubble;
      if (!element) return;
      element.addEventListener("pointerenter", hold);
      element.addEventListener("pointerleave", scheduleClose);
      return () => {
        element.removeEventListener("pointerenter", hold);
        element.removeEventListener("pointerleave", scheduleClose);
      };
    });
    return () => {
      close();
      node.removeEventListener("pointerover", enter);
      node.removeEventListener("pointerout", leave);
      window.removeEventListener("pointerdown", pointerdown, true);
      window.removeEventListener("scroll", scroll, true);
      window.removeEventListener("keydown", keydown, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
    };
  });
</script>

{#if content}
  <div class="prompt-tooltip" role="tooltip" bind:this={bubble}
    style:left={position ? `${position.x}px` : undefined} style:top={position ? `${position.y}px` : undefined}
    style:visibility={position ? "visible" : "hidden"}>
    {#if content.name}<div class="file-name">{content.name}</div>{/if}
    <div class="prompt-text">{content.prompt}</div>
  </div>
{/if}

<style>
  .prompt-tooltip {
    position: fixed;
    z-index: calc(var(--z-menu) - 2);
    box-sizing: border-box;
    width: max-content;
    max-width: min(480px, calc(100vw - 16px));
    max-height: min(45vh, 320px);
    overflow: auto;
    overscroll-behavior: contain;
    padding: 8px 12px;
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-md);
    background: var(--background-solid);
    color: var(--text-primary);
    box-shadow: var(--shadow-tooltip);
    font-size: var(--font-size-caption, 12px);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }
  .file-name { color: var(--text-secondary); margin-bottom: 4px; }
  .prompt-text { white-space: pre-wrap; }
</style>
