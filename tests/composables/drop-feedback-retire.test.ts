import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { compileModule } from "svelte/compiler";
import ts from "typescript";
import * as client from "svelte/internal/client";
vi.mock("$lib/state/drag.svelte", () => ({ dragState: { acceptsFileDrag: () => true, acceptsFileDrop: () => true } }));
import { retireDropFeedback, useBackgroundDropFeedback, useDropTarget } from "$lib/composables/use-drop-target.svelte";
import type { FileEntry } from "$lib/domain/file";

// Folder drop feedback belongs to one gesture (#1242 review): a drop, a drag
// end or leaving the window retires it everywhere, including feedback whose
// surface unmounted (a closing spring peek) before any leave could reach it.
const folder = (path: string): FileEntry => ({ path, name: path.split("/").at(-1)!, kind: "directory", size: 0, modified: "" });
const over = (copy = false) => ({
  preventDefault: () => {}, ctrlKey: copy, metaKey: copy, altKey: false, shiftKey: false,
  dataTransfer: { dropEffect: "none" },
}) as unknown as DragEvent;

describe("drop feedback lifetime", () => {
  it("a retired gesture's feedback reads as gone, and the next gesture starts clean", () => {
    const targets = useDropTarget({ onRefresh: () => {} });
    const others = useDropTarget({ onRefresh: () => {} });
    targets.handleDragOver(over(true), folder("/r/Inbox"));
    others.handleDragOver(over(), folder("/r/Archive"));
    expect(targets.isDropTarget("/r/Inbox")).toBe(true);
    expect(targets.isCopyDrop("/r/Inbox")).toBe(true);
    expect(others.isDropTarget("/r/Archive")).toBe(true);

    retireDropFeedback();
    expect(targets.isDropTarget("/r/Inbox")).toBe(false);
    expect(targets.isCopyDrop("/r/Inbox")).toBe(false);
    expect(others.isDropTarget("/r/Archive")).toBe(false);

    // The next drag over another folder does not revive the old one.
    targets.handleDragOver(over(), folder("/r/Empty"));
    expect(targets.isDropTarget("/r/Empty")).toBe(true);
    expect(targets.isDropTarget("/r/Inbox")).toBe(false);
    expect(targets.isCopyDrop("/r/Empty")).toBe(false);
  });

  it("a file entry never shows folder feedback", () => {
    const targets = useDropTarget({ onRefresh: () => {} });
    targets.handleDragOver(over(), { ...folder("/r/a.txt"), kind: "file" });
    expect(targets.isDropTarget("/r/a.txt")).toBe(false);
  });

  it("the listing background's highlight is retired with the gesture, though no leave or drop reached it (#1269)", () => {
    const background = useBackgroundDropFeedback();
    background.set(true);
    expect(background.active).toBe(true);
    retireDropFeedback();
    expect(background.active).toBe(false);
    // The next gesture highlights it again.
    background.set(true);
    expect(background.active).toBe(true);
    background.set(false);
    expect(background.active).toBe(false);
  });

  it("re-highlights the same folder on subsequent drags in Svelte 5 client reactivity (#2020)", () => {
    // Compile the production module in client mode: Vitest's SSR transform
    // drops reactive signal tracking and missed that a non-$state `epoch`
    // unsubscribes `dropTargets` when `retireDropFeedback()` short-circuits `&&`.
    const source = readFileSync(new URL("../../src/lib/composables/use-drop-target.svelte.ts", import.meta.url), "utf8");
    const javascript = ts.transpileModule(source, {
      compilerOptions: { target: ts.ScriptTarget.ESNext, module: ts.ModuleKind.ESNext },
    }).outputText;
    const compiled = compileModule(javascript, { generate: "client" }).js.code
      .replace("import * as $ from 'svelte/internal/client';", "")
      .replace(/import\s+[^;]+;/g, "")
      .replaceAll("export ", "");
    const mod = new Function("$", "isCopyModifier", "dropIntoDirectory", "dragState",
      `${compiled}\nreturn { retireDropFeedback, useDropTarget };`)(
      client,
      (e: { ctrlKey?: boolean }) => !!e.ctrlKey,
      async () => {},
      { acceptsFileDrag: () => true, acceptsFileDrop: () => true },
    ) as { retireDropFeedback: typeof retireDropFeedback; useDropTarget: typeof useDropTarget };

    const targets = mod.useDropTarget({ onRefresh: () => {} });
    const inbox = folder("/r/Inbox");
    let highlighted = false;
    let copyHighlighted = false;
    const dispose = client.effect_root(() => {
      client.render_effect(() => {
        highlighted = targets.isDropTarget(inbox.path);
        copyHighlighted = targets.isCopyDrop(inbox.path);
      });
    });
    try {
      client.flush();
      expect(highlighted).toBe(false);

      // Drag #1 highlights the folder.
      client.flush(() => targets.handleDragOver(over(false), inbox));
      expect(highlighted).toBe(true);
      expect(copyHighlighted).toBe(false);

      // Drop/end retires feedback, advancing feedbackEpoch.
      client.flush(() => mod.retireDropFeedback());
      expect(highlighted).toBe(false);

      // Drag #2 in the same directory (same mounted FileItem) must highlight again.
      client.flush(() => targets.handleDragOver(over(true), inbox));
      expect(highlighted).toBe(true);
      expect(copyHighlighted).toBe(true);
    } finally {
      dispose();
    }
  });
});
