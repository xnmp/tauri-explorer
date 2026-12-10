import { browser, $, expect } from "@wdio/globals";
import { basename } from "node:path";
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { domText, navigateTo, resetNativeKeybindings } from "./helpers";
import { createNativeFixtureDirectory } from "../native-qualification";

/**
 * Embedded terminal against the real binary (issue #139): a genuine PTY
 * running the user's shell. Verifies output streaming (the shell prompt /
 * command echo arrives), input round-trips (typed command executes), and
 * that the shell starts in the explorer's directory.
 *
 * xterm.js renders into a canvas/DOM hybrid; the reliable text source is
 * the accessibility tree it maintains (.xterm-accessibility) — but that is
 * enabled on demand. Instead we read the buffer through the terminal's
 * live DOM rows (.xterm-rows), which WebKitWebDriver exposes via
 * textContent (rendered-text clipping doesn't apply, see helpers.ts).
 */

async function toggleTerminal(): Promise<void> {
  // Default shortcut for general.openTerminal (Ctrl+Backquote, #2104).
  await browser.keys(["Control", "`"]);
}

async function terminalText(): Promise<string> {
  return domText(".terminal-panel .xterm-rows");
}

async function sendTerminalCommand(
  input: ReturnType<typeof $>,
  command: string,
): Promise<void> {
  await browser.execute((element: HTMLElement) => element.focus(), input);
  await browser.waitUntil(() => input.isFocused(), {
    timeout: 2_000,
    timeoutMsg: "xterm input never received focus",
  });
  // One Send Keys payload. Per-character typing used to hide the app's own
  // input reordering (#709); keystrokes must now arrive in order however fast
  // the driver sends them.
  await input.addValue(command);
  await browser.keys("Enter");
}

describe("embedded terminal", () => {
  before(async () => { await resetNativeKeybindings(); });
  it("opens with Ctrl+` and shows a live shell", async () => {
    await $(".file-list").waitForExist({ timeout: 15_000 });
    await toggleTerminal();
    await $(".terminal-panel .xterm").waitForDisplayed({ timeout: 10_000 });

    // A prompt (any output at all) must arrive from the PTY. Generous
    // budget: PTY spawn + shell rc files regularly exceed 15s on loaded
    // shared CI runners (this flaked on ~4 of 5 runs at 15s).
    await browser.waitUntil(async () => (await terminalText()).trim().length > 0, {
      timeout: 45_000,
      timeoutMsg: "no shell output ever arrived in the terminal",
    });
  });

  it("round-trips input: a typed command executes and its output appears", async () => {
    // Type through the helper textarea xterm maintains.
    const input = await $(".terminal-panel textarea.xterm-helper-textarea");
    await input.waitForExist();

    // Never type into a shell that hasn't prompted yet — keystrokes sent
    // during init are swallowed on Windows (conpty) and the test then
    // waits forever for output of a command that never ran.
    await browser.waitUntil(async () => (await terminalText()).trim().length > 0, {
      timeout: 45_000,
      timeoutMsg: "shell never became ready for input",
    });

    const marker = `e2e-terminal-${Date.now()}`;
    const markerEchoed = async () => {
      const text = await terminalText();
      // The marker must appear at least twice: command echo + output —
      // proving execution, not just local echo.
      return text.split(marker).length >= 3;
    };

    // DOM inspection does not preserve xterm's input focus on WebView2.
    // Establish and observe focus, then deliver Enter as a WebDriver key
    // instead of relying on a newline embedded in element text input.
    await sendTerminalCommand(input, `echo ${marker}`);
    await browser.waitUntil(markerEchoed, {
      timeout: 20_000,
      timeoutMsg: "echoed command output never appeared",
    });
  });

  (process.platform === "linux" ? it : it.skip)("pastes OS clipboard text into the real shell (#732)", async () => {
    await $(".file-list").waitForExist({ timeout: 15_000 });
    if (!(await $(".terminal-panel").isDisplayed())) await toggleTerminal();
    await $(".terminal-panel .xterm").waitForDisplayed({ timeout: 10_000 });
    await browser.waitUntil(async () => (await terminalText()).trim().length > 0, { timeout: 45_000 });
    const marker = `terminal-paste-${Date.now()}`;
    // The driver and app share only this isolated Xvfb clipboard. Supplying
    // it externally catches WebKit's clipboard permissions and the xterm key
    // path; a mocked browser clipboard would not exercise either one.
    // xclip forks a clipboard owner; discard its inherited output handles so
    // the fixture writer can return while that owner serves the app's read.
    execFileSync("xclip", ["-selection", "clipboard"], {
      input: `echo ${marker}`,
      stdio: ["pipe", "ignore", "ignore"],
    });
    const input = await $(".terminal-panel textarea.xterm-helper-textarea");
    await browser.execute((element: HTMLElement) => element.focus(), input);
    await browser.waitUntil(() => input.isFocused(), { timeout: 2_000 });
    await browser.keys(["Control", "v"]);
    await browser.keys("Enter");
    try {
      await browser.waitUntil(async () => (await terminalText()).split(marker).length >= 3, {
        timeout: 15_000,
        timeoutMsg: "pasted clipboard command never executed in the terminal",
      });
      mkdirSync("screenshots/fix/terminal-paste-native-fallback", { recursive: true });
      await browser.saveScreenshot("screenshots/fix/terminal-paste-native-fallback/native-terminal-paste.png");
    } catch (error) {
      const app = await browser.execute((marker: string) => ({
        focused: document.activeElement?.className,
        secure: window.isSecureContext,
        clipboard: typeof navigator.clipboard?.readText,
        rowsContainMarker: document.querySelector(".terminal-panel .xterm-rows")?.textContent?.includes(marker),
        rowLength: document.querySelector(".terminal-panel .xterm-rows")?.textContent?.length,
      }), marker);
      const osClipboard = execFileSync("xclip", ["-o", "-selection", "clipboard"], { encoding: "utf8" });
      console.error("[terminal-paste-diagnostics]", JSON.stringify({ app, osMatches: osClipboard === `echo ${marker}`, osLength: osClipboard.length }));
      throw error;
    }
  });

  it("shell starts in the explorer's current directory", async () => {
    const input = await $(".terminal-panel textarea.xterm-helper-textarea");
    await sendTerminalCommand(input, "pwd");

    // The app is launched with cwd = the test workspace (see wdio config);
    // pwd output must contain the explorer's path shown in the status bar.
    const statusPath = (await $(".status-path").getAttribute("title")) ?? "";
    expect(statusPath.length).toBeGreaterThan(0);
    await browser.waitUntil(
      async () => (await terminalText()).includes(statusPath),
      {
        timeout: 15_000,
        timeoutMsg: `pwd output never showed ${statusPath}`,
      },
    );
  });

  it("Ctrl+` from inside the terminal hides the panel and keeps the session", async () => {
    await toggleTerminal();
    await browser.waitUntil(
      async () => !(await $(".terminal-panel").isDisplayed()),
      { timeout: 5_000, timeoutMsg: "panel never hid" },
    );
    // Still mounted — the shell session survives the toggle.
    await expect($(".terminal-panel")).toExist();

    // Reopen: previous scrollback is still there (same session, no respawn).
    await toggleTerminal();
    await $(".terminal-panel .xterm").waitForDisplayed({ timeout: 5_000 });
    const text = await terminalText();
    expect(text).toContain("pwd");
  });

  // ── cwd sync (issue #149) ───────────────────────────────────────────────────
  // Busy detection + injected `cd` are Unix (tty foreground-pgrp) concepts; the
  // cmd.exe `pwd`/OSC-7 story on Windows is different, so scope these to Unix.
  const isUnix = process.platform !== "win32";
  const shell = basename(process.env.SHELL ?? "");
  const shellEmitsOsc7 = shell === "zsh" || shell === "fish";

  (isUnix ? it : it.skip)(
    "terminal follows explorer: navigating the pane cd's the shell",
    async () => {
      // Ensure the panel is open and focused.
      if (!(await $(".terminal-panel").isDisplayed())) {
        await toggleTerminal();
      }
      await $(".terminal-panel .xterm").waitForDisplayed({ timeout: 5_000 });

      const target = createNativeFixtureDirectory("te-cwd-");
      await navigateTo(target);

      const input = await $(".terminal-panel textarea.xterm-helper-textarea");
      await input.waitForExist();
      await sendTerminalCommand(input, "pwd");

      await browser.waitUntil(async () => (await terminalText()).includes(target), {
        timeout: 15_000,
        timeoutMsg: `terminal never cd'd to the navigated dir ${target}`,
      });
    },
  );

  (isUnix && shellEmitsOsc7 ? it : it.skip)(
    "explorer follows terminal: `cd` in the shell moves the pane",
    async () => {
      // Only zsh (via the ZDOTDIR shim) and fish emit OSC 7; bash in CI won't,
      // so this is skipped there.
      if (!(await $(".terminal-panel").isDisplayed())) {
        await toggleTerminal();
      }
      await $(".terminal-panel .xterm").waitForDisplayed({ timeout: 5_000 });

      const input = await $(".terminal-panel textarea.xterm-helper-textarea");
      await input.waitForExist();
      await sendTerminalCommand(input, "cd /tmp");

      await browser.waitUntil(
        async () => (await $(".status-path").getAttribute("title")) === "/tmp",
        { timeout: 15_000, timeoutMsg: "status bar path never followed the shell to /tmp" },
      );
    },
  );
});
