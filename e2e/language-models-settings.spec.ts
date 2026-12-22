import { test, expect } from "./fixtures";
import { HOME_URL, waitForEntries } from "./helpers";
async function openSettings(page: import("@playwright/test").Page) {
  await page.goto(HOME_URL); await waitForEntries(page);
  await page.evaluate(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: ",", ctrlKey: true, bubbles: true, cancelable: true })));
  await expect(page.getByLabel("Enable language models", { exact: true })).toBeVisible();
}
/** Close and reopen the dialog, so the form shows what was saved. */
async function reopenSettings(page: import("@playwright/test").Page) {
  await page.getByRole("button", { name: "Close settings" }).click();
  await expect(page.locator(".settings-dialog")).toHaveCount(0);
  await page.keyboard.press("Control+,");
  await expect(page.getByLabel("Enable language models", { exact: true })).toBeVisible();
}
const save = (page: import("@playwright/test").Page) => page.getByRole("group", { name: "Unsaved changes" }).getByRole("button", { name: "Save", exact: true });
test("custom text connection persists a prefix/model and explicitly tests the saved provider", async ({ page }) => {
  await openSettings(page);
  await page.getByRole("button", { name: "Add profile", exact: true }).click();
  await page.getByLabel("Name", { exact: true }).fill("DeepSeek custom");
  await page.getByRole("combobox", { name: "Protocol", exact: true }).selectOption("openai-chat-completions");
  await page.getByLabel("API root", { exact: true }).fill("https://example.test/custom/v1/");
  await page.getByLabel("Model ID", { exact: true }).fill("deepseek-user-model");
  await page.getByRole("combobox", { name: "Credential source", exact: true }).selectOption("environment");
  await page.getByLabel("Environment variable", { exact: true }).fill("DEEPSEEK_API_KEY");
  await expect(page.getByRole("button", { name: "Test generation", exact: true })).toBeDisabled();
  await save(page).click();
  await expect(page.getByText("Language model settings saved.", { exact: true })).toBeVisible();
  await expect(save(page)).toHaveCount(0);
  await page.getByRole("button", { name: "Make default", exact: true }).click();
  await save(page).click();
  await page.getByRole("button", { name: "Check connection", exact: true }).click();
  await expect(page.getByText("Local checks passed. Generation and remote authentication have not been tested.", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Test generation", exact: true }).click();
  await expect(page.getByText("Test generated: Connection test succeeded", { exact: true })).toBeVisible();
  await reopenSettings(page);
  await expect(page.getByLabel("API root", { exact: true })).toHaveValue("https://example.test/custom/v1/");
  await expect(page.getByLabel("Model ID", { exact: true })).toHaveValue("deepseek-user-model");
  await expect(page.getByLabel("Environment variable", { exact: true })).toHaveValue("DEEPSEEK_API_KEY");
  await expect(page.getByRole("button", { name: "Delete profile", exact: true })).toBeDisabled();
  await expect(page.locator(".profile", { hasText: "DeepSeek custom" })).toContainText("Default");
});
test("key replacement stays write-only and explicit clearing removes its presence", async ({ page }) => {
  await openSettings(page);
  await page.getByRole("combobox", { name: "Protocol", exact: true }).selectOption("openai-chat-completions");
  await save(page).click();
  await page.getByLabel("Replacement API key", { exact: true }).fill("fixture-not-a-real-key");
  await page.getByRole("button", { name: "Replace API key", exact: true }).click();
  await expect(page.getByLabel("Replacement API key", { exact: true })).toHaveValue("");
  await expect(page.getByText(/Credential present/)).toBeVisible();
  await reopenSettings(page);
  await expect(page.getByLabel("Replacement API key", { exact: true })).toHaveValue("");
  await page.getByRole("button", { name: "Clear credential", exact: true }).click();
  await expect(page.getByText(/No credential available/)).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Credential source", exact: true })).toHaveValue("none");
});
test("AI search synonyms find the manager and disabling allows removing the final profile", async ({ page }) => {
  await openSettings(page);
  for (const term of ["LLM", "Claude", "DeepSeek", "endpoint", "API key"]) {
    await page.locator(".settings-search").fill(term);
    await expect(page.getByLabel("Enable language models", { exact: true })).toBeVisible();
  }
  await page.getByLabel("Enable language models", { exact: true }).uncheck();
  await page.getByRole("button", { name: "Delete profile", exact: true }).click();
  await save(page).click();
  await reopenSettings(page);
  await expect(page.getByLabel("Enable language models", { exact: true })).not.toBeChecked();
  await expect(page.getByText("Add a profile to configure a language model.", { exact: true })).toBeVisible();
  await page.getByLabel("Enable language models", { exact: true }).check();
  await save(page).click();
  await expect(page.getByRole("alert")).toContainText("Select an existing default profile");
});

test("language settings remain keyboard operable and fit a narrow viewport", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 768 });
  await openSettings(page);
  // The heading renders while settings load; Tab only reaches the control once it exists.
  const enabled = page.getByLabel("Enable language models", { exact: true });
  await expect(enabled).toBeVisible();
  await page.locator(".settings-search").fill("LLM");
  await page.locator(".settings-search").press("Tab");
  // Tab passes the sections that match, then Close, and reaches the form.
  const close = page.getByRole("button", { name: "Close settings" });
  for (let i = 0; i < 12 && !(await close.evaluate(el => el === document.activeElement)); i++) await page.keyboard.press("Tab");
  await expect(close).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(enabled).toBeFocused(); await page.keyboard.press("Space");
  await expect(enabled).not.toBeChecked();
  // Unsaved now, so the save bar shows too; nothing may scroll sideways.
  await expect(save(page)).toBeVisible();
  const bounds = await page.locator(".settings-dialog").evaluate(dialog => {
    const pane = dialog.querySelector(".dialog-content")!;
    const { left, right } = dialog.getBoundingClientRect();
    return { left, right, overflow: pane.scrollWidth - pane.clientWidth };
  });
  expect(bounds.left).toBeGreaterThanOrEqual(0); expect(bounds.right).toBeLessThanOrEqual(320); expect(bounds.overflow).toBeLessThanOrEqual(0);
});

test("language settings use the dialog's shared control chrome, not native widgets (#1658)", async ({ page }) => {
  await openSettings(page);
  await expect(page.getByLabel("Enable language models", { exact: true })).toBeVisible();
  const section = page.locator(".language-models");
  const chrome = await section.evaluate(root => {
    const style = (el: Element) => getComputedStyle(el);
    const selects = [...root.querySelectorAll("select")].map(el => ({ cls: el.className, appearance: style(el).appearance, height: el.getBoundingClientRect().height }));
    const inputs = [...root.querySelectorAll("input:not([type=checkbox])")].map(el => ({ cls: el.className, height: el.getBoundingClientRect().height, radius: style(el).borderTopLeftRadius }));
    const buttons = [...root.querySelectorAll("button")].map(el => el.className);
    const checkboxes = [...root.querySelectorAll("input[type=checkbox]")].map(el => ({ appearance: style(el).appearance, width: el.getBoundingClientRect().width }));
    const reference = document.querySelector(".color-theme-select");
    return { selects, inputs, buttons, checkboxes, referenceRadius: reference ? style(reference).borderTopLeftRadius : null };
  });
  expect(chrome.selects.length).toBeGreaterThan(0);
  for (const select of chrome.selects) {
    expect(select.cls).toContain("settings-select");
    expect(select.appearance).toBe("none");
  }
  expect(chrome.inputs.length).toBeGreaterThan(0);
  for (const input of chrome.inputs) {
    expect(input.cls).toContain("settings-input");
    expect(input.radius).toBe(chrome.referenceRadius);
  }
  // Text fields and dropdowns share one height so the form reads as a single grid.
  const heights = new Set([...chrome.selects, ...chrome.inputs].map(control => Math.round(control.height)));
  expect(heights.size).toBe(1);
  expect(chrome.buttons.length).toBeGreaterThan(0);
  for (const cls of chrome.buttons) expect(cls).toContain("settings-button");
  expect(chrome.checkboxes.length).toBeGreaterThan(0);
  for (const checkbox of chrome.checkboxes) {
    expect(checkbox.appearance).toBe("none");
    expect(checkbox.width).toBeGreaterThanOrEqual(36);
  }
  await expect(save(page)).toHaveCount(0);
  await page.getByLabel("Name", { exact: true }).fill("Renamed");
  await expect(save(page)).toHaveClass(/primary/);
  await expect(page.getByRole("button", { name: "Delete profile", exact: true })).toHaveClass(/danger/);
});

test("the save bar appears only for unsaved edits, and Discard restores the saved form", async ({ page }) => {
  await openSettings(page);
  const name = page.getByLabel("Name", { exact: true });
  const original = await name.inputValue();
  const bar = page.getByRole("group", { name: "Unsaved changes" });
  await expect(bar).toHaveCount(0);
  await name.fill("Draft name");
  await expect(bar).toBeVisible();
  // The draft survives a look at another section.
  await page.getByRole("button", { name: "Appearance", exact: true }).click();
  await expect(name).toBeHidden();
  await page.getByRole("button", { name: "AI", exact: true }).click();
  await expect(name).toHaveValue("Draft name");
  await bar.getByRole("button", { name: "Discard", exact: true }).click();
  await expect(bar).toHaveCount(0);
  await expect(name).toHaveValue(original);
});

test("profiles open one at a time and collapse again", async ({ page }) => {
  await openSettings(page);
  await page.getByRole("button", { name: "Add profile", exact: true }).click();
  await expect(page.getByLabel("Name", { exact: true })).toHaveValue("New connection");
  await page.locator(".profile-header").first().click();
  await expect(page.getByLabel("Name", { exact: true })).toHaveCount(1);
  await expect(page.getByLabel("Name", { exact: true })).not.toHaveValue("New connection");
  await page.locator(".profile-header").first().click();
  await expect(page.getByLabel("Name", { exact: true })).toHaveCount(0);
});
