/**
 * E2E: AI-generated Details columns (#1884, #1886). Right-click a column
 * header, Add AI column…, describe the property; the mock backend's
 * deterministic folder agent (`mock-ai.ts`: each asked name's extension in
 * capitals, "NONE" without one) fills the rows from ONE `ai_agent_run` job
 * for the folder. Asserts what the user sees: the new header, each row's
 * value, one job, the values surviving a relaunch without a new job, the
 * on-demand refresh, removal, and the settings fallback without an agent.
 */
import { test, expect, type Page } from "./fixtures";
import { waitForEntries } from "./helpers";
import { MOCK_LOCAL_KEYS, type MockControl } from "../src/lib/api/mock-control";

const FOLDER = "/home/ai-columns";
const FILES: Record<string, string> = {
  "report.pdf": "PDF", "notes.txt": "TXT", "photo.JPG": "JPG", "README": "NONE", "Archive": "NONE",
};
const CELL = '[data-cell="ai-columns.file-extension-in-caps:value"]';
const LABEL = "File extension in caps";
const SHOTS = "screenshots/feat/ai-columns-plugin";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(({ folder, names }) => {
    const control = ((window as unknown as { __mockControl?: MockControl }).__mockControl ??= {});
    control.directoryEntries = (path) => path === folder ? names.map((name, i) => ({
      name, path: `${folder}/${name}`, kind: name === "Archive" ? "directory" as const : "file" as const,
      size: 1000 * (i + 1), modified: "2026-03-01T10:00:00Z",
    })) : [];
    control.invokeArgs = { merge_config_file: [], ai_agent_run: [] };
  }, { folder: FOLDER, names: Object.keys(FILES) });
});

const headers = (page: Page) => page.locator(".column-headers:visible");
const row = (page: Page, name: string) => page.locator(`.entry-item[data-path="${FOLDER}/${name}"]:visible`);
const control = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __mockControl: MockControl }).__mockControl;
  return {
    counts: c.invokeCounts ?? {},
    merges: (c.invokeArgs?.merge_config_file ?? []) as { filename: string; changes: { set: Record<string, unknown>; remove: string[] } }[],
    jobs: (c.invokeArgs?.ai_agent_run ?? []) as { folder: string; input: string }[],
  };
});

async function openFolder(page: Page) {
  await page.goto(`/?path=${FOLDER}`);
  await waitForEntries(page);
  await expect(row(page, "report.pdf")).toBeVisible();
}

async function openHeaderMenu(page: Page) {
  await headers(page).click({ button: "right", position: { x: 40, y: 10 } });
  const menu = page.locator(".column-menu");
  await expect(menu).toBeVisible();
  return menu;
}

async function expectFilled(page: Page) {
  for (const [name, value] of Object.entries(FILES)) await expect(row(page, name).locator(CELL)).toHaveText(value);
}

test("an AI column fills from a description, survives a relaunch and can be removed", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 640 });
  await openFolder(page);

  const menu = await openHeaderMenu(page);
  const add = menu.locator('[data-column-menu-item="ai-columns.add"]');
  await expect(add).toHaveText("Add AI column…");
  await add.click();
  await expect(menu).toBeHidden();

  const dialog = page.locator(".ai-column-dialog");
  await expect(dialog).toBeVisible();
  const input = dialog.locator(".ai-column-description");
  await expect(input).toBeFocused();
  await expect(dialog.getByRole("button", { name: "Add" })).toBeDisabled();
  await input.fill("file extension in caps");
  await dialog.getByRole("button", { name: "Add" }).click();
  await expect(dialog).toBeHidden();

  await expect(headers(page).getByText(LABEL, { exact: true })).toBeVisible();
  await expectFilled(page);
  // One agent job for the whole folder, asked about every listed name.
  const { jobs } = await control(page);
  expect(jobs).toHaveLength(1);
  expect(jobs[0].folder).toBe(FOLDER);
  expect(JSON.parse(jobs[0].input.slice(jobs[0].input.lastIndexOf("\n") + 1)).sort()).toEqual(Object.keys(FILES).sort());
  await page.screenshot({ path: `${SHOTS}/column-filled.png`, animations: "disabled" });

  // The definition and the answers reach plugin storage (values on a debounce).
  // Storage writes are per-key merges (#2093): the file is their sum.
  let saved = "";
  await expect.poll(async () => {
    const merges = (await control(page)).merges.filter((merge) => merge.filename === "plugin.ai-columns.json");
    const file = merges.reduce<Record<string, unknown>>((doc, { changes }) => {
      const next = { ...doc };
      for (const key of changes.remove) delete next[key];
      return Object.assign(next, changes.set);
    }, {});
    saved = JSON.stringify(file);
    return saved.includes('"PDF"') && saved.includes(LABEL);
  }, { timeout: 8000 }).toBe(true);

  // Relaunch with that storage: the column and values return without a new job.
  await page.evaluate(({ key, data }) => localStorage.setItem(key, JSON.stringify({ "plugin.ai-columns.json": data })), { key: MOCK_LOCAL_KEYS.configSeed, data: saved });
  await page.reload();
  await waitForEntries(page);
  await expect(headers(page).getByText(LABEL, { exact: true })).toBeVisible();
  await expectFilled(page);
  expect((await control(page)).counts.ai_agent_run ?? 0).toBe(0);

  // Refresh reruns the folder's job on demand.
  const refreshMenu = await openHeaderMenu(page);
  await refreshMenu.locator('[data-column-menu-item="ai-columns.refresh"]').click();
  await expectFilled(page);
  await expect.poll(async () => (await control(page)).counts.ai_agent_run ?? 0).toBe(1);

  const after = await openHeaderMenu(page);
  await after.locator('[data-column-menu-item="ai-columns.remove-file-extension-in-caps"]').click();
  await expect(headers(page).getByText(LABEL, { exact: true })).toHaveCount(0);
  await expect(row(page, "report.pdf").locator(CELL)).toHaveCount(0);
  const reopened = await openHeaderMenu(page);
  await expect(reopened.locator('[data-column-menu-item^="ai-columns.remove-"]')).toHaveCount(0);
});

test("without a folder-agent connection, Add AI column… opens the language model settings", async ({ page }) => {
  await page.addInitScript(() => {
    ((window as unknown as { __mockControl?: MockControl }).__mockControl ??= {}).aiAgentUnavailable = true;
  });
  await openFolder(page);
  const menu = await openHeaderMenu(page);
  await menu.locator('[data-column-menu-item="ai-columns.add"]').click();
  await expect(page.locator(".settings-dialog")).toBeVisible();
  await expect(page.locator(".settings-dialog .language-models")).toBeAttached();
  await expect(page.locator(".ai-column-dialog")).toHaveCount(0);
  expect((await control(page)).counts.ai_agent_run ?? 0).toBe(0);
});
