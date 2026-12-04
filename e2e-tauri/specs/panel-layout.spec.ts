/** Real WebKitGTK layout and keyboard input with optional panels and native files. */
import { browser, $, expect } from "@wdio/globals";
import fs from "node:fs";
import path from "node:path";
import { navigateTo } from "./helpers";
import { createNativeFixtureDirectory } from "../native-qualification";

const scratch = createNativeFixtureDirectory("explorer-panel-layout-");
const directory = path.join(scratch, "current");
async function command(label: string) {
  await browser.keys(["Control", "Shift", "p"]);
  const input = $(".command-palette-dialog input");
  await input.waitForDisplayed(); await input.setValue(label);
  await browser.keys("Enter");
  await $(".command-palette-dialog").waitForDisplayed({ reverse: true });
}

describe("native inline panel layout", () => {
  before(() => { fs.mkdirSync(directory); fs.writeFileSync(path.join(directory, "panel-proof.txt"), "real file"); });

  it("keeps real files reachable beside inline panels and reserves separator keys", async () => {
    await browser.setWindowSize(800, 600);
    await navigateTo(directory);
    await command("Split Pane Right");
    await navigateTo(directory);
    await command("Miller Columns: 1 Layer");
    if (!await $(".explorer-pane.active .scm-panel").isExisting()) await command("Toggle Source Control Panel");
    await $(".explorer-pane.active .miller-columns").waitForDisplayed();
    // Panes shrink to fit the window (#2005): in a pane too narrow for both
    // panels the list keeps its reserve, and the workspace never scrolls.
    await browser.waitUntil(async () => await browser.execute(() => {
      const list = document.querySelector(".explorer-pane.active .file-list");
      const workspace = document.querySelector(".pane-container");
      if (!list || !workspace) return false;
      workspace.scrollLeft = 200;
      return list.clientWidth >= 95 && workspace.scrollLeft === 0;
    }), { timeoutMsg: "a narrow pane's inline panels consumed the native file list or scrolled the workspace" });
    // Wide enough that each split pane holds the list's 240px beside both
    // panels' minimums (Miller 120, SCM 200; domain/inline-panels.ts).
    await browser.setWindowSize(1500, 700);
    await browser.waitUntil(async () => await browser.execute(() =>
      (document.querySelector(".explorer-pane.active .file-list")?.clientWidth ?? 0) >= 238),
    { timeoutMsg: "inline panels consumed native file-list width" });
    const file = $('.explorer-pane.active .file-list .entry-item[data-path$="panel-proof.txt"]');
    await file.waitForDisplayed();
    try {
      // WebKitGTK's rendered-text command reports an empty string for this
      // scrolled inline span despite its nonzero, in-viewport text rectangle.
      // Assert the actual filename geometry and hit target as well as content.
      await browser.waitUntil(async () => await browser.execute(() => {
        const name = document.querySelector('.explorer-pane.active .file-list .entry-item[data-path$="panel-proof.txt"] .entry-name');
        const container = name?.closest(".pane-container");
        if (!name || !container || name.textContent !== "panel-proof.txt") return false;
        const range = document.createRange();
        range.selectNodeContents(name);
        const text = range.getBoundingClientRect();
        const clip = container.getBoundingClientRect();
        return text.width > 0 && text.height > 0
          && text.left >= Math.max(0, clip.left)
          && text.right <= Math.min(innerWidth, clip.right)
          && text.top >= Math.max(0, clip.top)
          && text.bottom <= Math.min(innerHeight, clip.bottom)
          && [text.left + 1, text.right - 1].every(x =>
            name.contains(document.elementFromPoint(x, text.top + text.height / 2)));
      }), { timeoutMsg: "native filename is clipped, covered, or missing" });
    } catch (error) {
      try {
        console.error("[panel-layout geometry]", JSON.stringify(await browser.execute(() => {
          const viewport = document.querySelector(".pane-container") as HTMLElement | null;
          const pane = document.querySelector(".explorer-pane.active") as HTMLElement | null;
          const list = pane?.querySelector(".file-list") as HTMLElement | null;
          const name = pane?.querySelector('.entry-item[data-path$="panel-proof.txt"] .entry-name') as HTMLElement | null;
          const rect = (element: { getBoundingClientRect(): DOMRect } | null) => element ? (() => {
            const value = element.getBoundingClientRect();
            return { left: value.left, right: value.right, top: value.top, bottom: value.bottom, width: value.width, height: value.height };
          })() : null;
          const range = name ? document.createRange() : null;
          if (range && name) range.selectNodeContents(name);
          return {
            viewport: { rect: rect(viewport), clientWidth: viewport?.clientWidth, scrollWidth: viewport?.scrollWidth, scrollLeft: viewport?.scrollLeft },
            pane: rect(pane), list: rect(list), name: rect(name), text: name?.textContent,
            textRect: range ? rect(range) : null,
            style: name ? { display: getComputedStyle(name).display, visibility: getComputedStyle(name).visibility, overflow: getComputedStyle(name).overflow } : null,
            window: { width: innerWidth, height: innerHeight },
          };
        })));
      } catch (diagnosticError) {
        console.error("[panel-layout geometry] diagnostic collection failed", diagnosticError);
      }
      throw error;
    }
    await file.click(); await expect(file).toHaveElementClass("selected");
    const separator = $('.explorer-pane.active [aria-label="Resize source control panel"]');
    await separator.scrollIntoView();
    await browser.execute(() => {
      (document.querySelector('.explorer-pane.active [aria-label="Resize source control panel"]') as HTMLElement).focus();
    });
    const initial = Number(await separator.getAttribute("aria-valuenow"));
    await browser.keys("ArrowRight");
    await browser.waitUntil(async () => Number(await separator.getAttribute("aria-valuenow")) === initial + 10,
      { timeoutMsg: "native separator key did not resize SCM" });
    await expect(file).toHaveElementClass("selected");
    await command("Toggle Source Control Panel");
    await $(".explorer-pane.active .scm-panel").waitForExist({ reverse: true });
    await file.click(); await expect(file).toHaveElementClass("selected");
    fs.mkdirSync("screenshots/refactor/repo-health-cleanup", { recursive: true });
    await browser.saveScreenshot("screenshots/refactor/repo-health-cleanup/native-inline-panels.png");
  });
});
