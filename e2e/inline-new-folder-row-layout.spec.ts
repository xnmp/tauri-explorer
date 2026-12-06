/**
 * Inline new-folder editor matches real rows (#2054).
 *
 * With "Thumbnails in Details and List" on, rows are tall and draw a 48px
 * icon box, but the editor kept a 16px icon, its own padding, no Folder Peek
 * caret gutter and a 12px full-row input. It now draws the same icon
 * (RowIcon) in the same box as a real row, and its typed text starts where a
 * row's name does. Checked in Details and List, Folder Peek on and off.
 */
import { test, expect, type Page, type Locator } from "./fixtures";
import { switchViewMode } from "./helpers";

const SHOTS = "screenshots/fix/inline-new-folder-row-thumbnails";
const FOLDER = "/home/user/Pictures/vacation";

async function open(page: Page, settings: Record<string, unknown>) {
  await page.goto("/?path=/home/user/Pictures");
  await page.evaluate((s) => {
    localStorage.clear();
    localStorage.setItem("explorer-settings", JSON.stringify(s));
  }, settings);
  await page.reload();
  await page.locator(".entry-item:visible").first().waitFor({ timeout: 10000 });
}

async function box(locator: Locator) {
  const b = await locator.boundingBox();
  expect(b, "element has a layout box").not.toBeNull();
  return b!;
}

/** Left edge of the input's text: its box plus left border and padding. */
async function inputTextLeft(input: Locator) {
  return input.evaluate((el) => {
    const style = getComputedStyle(el);
    return el.getBoundingClientRect().left + parseFloat(style.borderLeftWidth) + parseFloat(style.paddingLeft);
  });
}

interface Parts { row: Locator; icon: Locator; name: Locator }

async function expectEditorMatchesRow(page: Page, real: Parts, editor: Omit<Parts, "name">) {
  const input = editor.row.locator(".new-folder-input");
  await expect(input).toBeFocused();

  const [realRow, realIcon, realName, editorRow, editorIcon] = await Promise.all([
    box(real.row), box(real.icon), box(real.name), box(editor.row), box(editor.icon),
  ]);
  // Same icon box size…
  expect(editorIcon.width).toBeCloseTo(realIcon.width, 0);
  expect(editorIcon.height).toBeCloseTo(realIcon.height, 0);
  expect(editorIcon.width).toBeCloseTo(48, 0);
  // …at the same offset inside the same-height row (offsets, so List's
  // column-flow cells compare like Details' single column).
  expect(Math.abs((editorIcon.x - editorRow.x) - (realIcon.x - realRow.x))).toBeLessThanOrEqual(1);
  expect(Math.abs((editorIcon.y - editorRow.y) - (realIcon.y - realRow.y))).toBeLessThanOrEqual(1);
  expect(Math.abs(editorRow.height - realRow.height)).toBeLessThanOrEqual(1);
  // The typed name starts where a row's name does.
  const textLeft = await inputTextLeft(input);
  expect(Math.abs((textLeft - editorRow.x) - (realName.x - realRow.x))).toBeLessThanOrEqual(1);
  // And it is set at the row name's size.
  const [inputSize, nameSize] = await Promise.all([
    input.evaluate((el) => getComputedStyle(el).fontSize),
    real.name.locator(".entry-name").evaluate((el) => getComputedStyle(el).fontSize),
  ]);
  expect(inputSize).toBe(nameSize);
  // A new folder shows the folder icon in the row's thumbnail box.
  await expect(editor.icon.locator('.row-thumbnail[data-row-thumbnail="icon"] svg')).toBeVisible();
}

test.describe("Inline new folder matches rows with thumbnails (#2054)", () => {
  for (const folderPeek of [true, false]) {
    test(`Details, Folder Peek ${folderPeek ? "on" : "off"}`, async ({ page }) => {
      await open(page, { rowThumbnails: true, folderPeek });
      const realRow = page.locator(`.details-view .file-item:visible[data-path="${FOLDER}"]`);
      await expect(realRow.locator(".row-thumbnail")).toBeVisible();
      await page.keyboard.press("Control+Shift+N");
      const editor = page.locator(".inline-new-folder:visible");
      await expect(editor).toBeVisible();

      await expectEditorMatchesRow(
        page,
        { row: realRow, icon: realRow.locator(".icon"), name: realRow.locator(".name-text") },
        { row: editor, icon: editor.locator(".new-folder-icon") },
      );
      // The input stays in the Name column instead of spanning the row.
      const [nameCell, input] = await Promise.all([box(realRow.locator(".name-cell")), box(editor.locator(".new-folder-input"))]);
      expect(input.x + input.width).toBeLessThanOrEqual(nameCell.x + nameCell.width + 1);
      if (folderPeek) await page.screenshot({ path: `${SHOTS}/details-thumbnails-new-folder.png` });
    });

    test(`List, Folder Peek ${folderPeek ? "on" : "off"}`, async ({ page }) => {
      await open(page, { rowThumbnails: true, folderPeek });
      await switchViewMode(page, "list");
      const realRow = page.locator(`.list-view .entry-item:visible[data-path="${FOLDER}"]`);
      await expect(realRow.locator(".row-thumbnail")).toBeVisible();
      await page.keyboard.press("Control+Shift+N");
      const editor = page.locator(".list-inline-new-folder:visible");
      await expect(editor).toBeVisible();
      await expect(editor).toHaveClass(folderPeek ? /list-columns-slot/ : /^(?!.*list-columns-slot)/);

      await expectEditorMatchesRow(
        page,
        { row: realRow, icon: realRow.locator(".list-icon"), name: realRow.locator("[data-drag-name]") },
        { row: editor, icon: editor.locator(".list-icon") },
      );
      if (folderPeek) await page.screenshot({ path: `${SHOTS}/list-thumbnails-new-folder.png` });
    });
  }
});
