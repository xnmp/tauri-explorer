/**
 * E2E Tests for thumbnail size setting (Small/Medium/Large/Extra Large).
 * Issue: tauri-explorer-jc83
 *
 * Verifies that changing the Thumbnail Size dropdown in Settings
 * updates tile icon dimensions and grid layout in TilesView.
 */

import { test, expect } from "./fixtures";
import {
  switchViewMode,
  seedSettings,
  waitForEntries,
  pressShortcut,
  openSettingsSection,
} from "./helpers";
import type { MockControl } from "../src/lib/api/mock-control";

async function waitForFileList(page: import("@playwright/test").Page) {
  await page.waitForSelector(".file-list");
  await page.locator(".entry-item").first().waitFor({ timeout: 10000 });
}

async function openSettings(page: import("@playwright/test").Page) {
  await page.keyboard.press("Control+,");
  const dialog = page.locator(".settings-dialog");
  await expect(dialog).toBeVisible({ timeout: 2000 });
  await openSettingsSection(page, "Appearance");
  return dialog;
}

async function setThumbnailSize(
  page: import("@playwright/test").Page,
  size: "small" | "medium" | "large" | "xlarge",
) {
  const dialog = await openSettings(page);

  // Find the Thumbnail Size row and its select
  const row = dialog.locator(".setting-row").filter({
    has: page.locator(".setting-label", { hasText: /^Thumbnail Size$/ }),
  });
  await row.scrollIntoViewIfNeeded();

  const select = row.locator("select");
  await select.selectOption(size);

  // Close settings
  await dialog.locator(".close-btn").click();
  await expect(dialog).not.toBeVisible();
}

test.describe("Thumbnail Size Setting", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/?path=/home/user");
    await page.evaluate(() => localStorage.clear());
    await page.reload();
    await waitForFileList(page);
  });

  test("settings dialog shows Thumbnail Size dropdown with 4 options", async ({ page }) => {
    const dialog = await openSettings(page);

    const row = dialog.locator(".setting-row").filter({
      has: page.locator(".setting-label", { hasText: /^Thumbnail Size$/ }),
    });
    await expect(row).toBeVisible();

    const select = row.locator("select");
    const options = await select.locator("option").allTextContents();
    expect(options).toEqual(["Small", "Medium", "Large", "Extra Large"]);

    // Default should be "small"
    await expect(select).toHaveValue("small");
  });

  test("changing to Medium increases tile icon size", async ({ page }) => {
    await switchViewMode(page, "tiles");

    // Get initial tile icon size (should be 48px for small)
    const initialSize = await page.locator(".tile-icon").first().evaluate((el) => {
      return getComputedStyle(el).width;
    });
    expect(initialSize).toBe("48px");

    // Change to Medium
    await setThumbnailSize(page, "medium");

    // Tile icon should now be 64px
    await expect
      .poll(() => page.locator(".tile-icon").first().evaluate((el) => getComputedStyle(el).width))
      .toBe("64px");
  });

  test("changing to Large increases tile icon size to 96px", async ({ page }) => {
    await switchViewMode(page, "tiles");

    await setThumbnailSize(page, "large");

    await expect
      .poll(() => page.locator(".tile-icon").first().evaluate((el) => getComputedStyle(el).width))
      .toBe("96px");
  });

  test("grid column min-width updates with thumbnail size", async ({ page }) => {
    await switchViewMode(page, "tiles");

    // Check CSS custom property for small (default)
    const smallMinCol = await page.locator(".tiles-view").evaluate((el) => {
      return getComputedStyle(el).getPropertyValue("--tile-min-col").trim();
    });
    expect(smallMinCol).toBe("84px");

    // Switch to xlarge
    await setThumbnailSize(page, "xlarge");

    await expect
      .poll(() =>
        page
          .locator(".tiles-view")
          .evaluate((el) => getComputedStyle(el).getPropertyValue("--tile-min-col").trim()),
      )
      .toBe("172px");
  });

  test("image thumbnails render at Large size in tiles view", async ({ page }) => {
    // Navigate to Pictures which has image files
    await page.goto("/?path=/home/user/Pictures");
    await waitForFileList(page);
    await switchViewMode(page, "tiles");

    // Set to Large
    await setThumbnailSize(page, "large");

    // Target an image file's tile explicitly — folder tiles also embed
    // (smaller) thumbnail containers in their previews at this size.
    const photoTile = page.locator(".tiles-view .entry-item").filter({ hasText: "photo1.jpg" });
    const thumbnailContainer = photoTile.locator(".thumbnail-container").first();
    await expect(thumbnailContainer).toBeVisible({ timeout: 5000 });

    // Thumbnail container display size matches tile icon size (96px for large)
    const containerSize = await thumbnailContainer.evaluate((el) => {
      return getComputedStyle(el).width;
    });
    expect(containerSize).toBe("96px");
  });

  test("image thumbnails render at Extra Large size in tiles view", async ({ page }) => {
    await page.goto("/?path=/home/user/Pictures");
    await waitForFileList(page);
    await switchViewMode(page, "tiles");

    // Set to Extra Large
    await setThumbnailSize(page, "xlarge");

    const photoTile = page.locator(".tiles-view .entry-item").filter({ hasText: "photo1.jpg" });
    const thumbnailContainer = photoTile.locator(".thumbnail-container").first();
    await expect(thumbnailContainer).toBeVisible({ timeout: 5000 });

    // Display size matches tile icon (128px for xlarge)
    const containerSize = await thumbnailContainer.evaluate((el) => {
      return getComputedStyle(el).width;
    });
    expect(containerSize).toBe("128px");
  });

  test("thumbnail size persists across page reloads", async ({ page }) => {
    await setThumbnailSize(page, "large");

    // Reload the page
    await page.reload();
    await waitForFileList(page);

    // Re-open settings and verify the value persisted
    const dialog = await openSettings(page);
    const row = dialog.locator(".setting-row").filter({
      has: page.locator(".setting-label", { hasText: /^Thumbnail Size$/ }),
    });
    const select = row.locator("select");
    await expect(select).toHaveValue("large");
  });
});


test("a thumbnail arriving during a pointer press preserves image selection and preview", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await seedSettings(page, {
    viewMode: "tiles",
    thumbnailSize: "xlarge",
    zoomLevel: 150,
    theme: "dark",
    iconTheme: "material",
  });
  await page.addInitScript(() => {
    const ready = new Promise<void>((resolve) => {
      document.addEventListener(
        "e2e-release-micro-thumbnail",
        () => resolve(),
        { once: true },
      );
    });
    const control = ((window as unknown as { __mockControl?: MockControl })
      .__mockControl ??= {});
    control.microThumbnail = async (path) => {
      await ready;
      const invokeUrl = "/src/lib/api/mock-invoke.ts";
      const { mockInvoke } = await import(/* @vite-ignore */ invokeUrl);
      return mockInvoke("get_thumbnail_data", { path, size: 16 });
    };
  });
  await page.goto("/?path=/home/user/Pictures");
  await waitForEntries(page);
  await switchViewMode(page, "tiles");
  const preview = page.locator(".preview-pane");
  if (!(await preview.isVisible())) await pressShortcut(page, " ", {});
  const row = page.locator('.entry-item[data-path="/home/user/Pictures/photo1.jpg"]');
  await row.scrollIntoViewIfNeeded();
  await expect(row.locator(".thumbnail-placeholder")).toBeVisible();
  await expect(row).toHaveAttribute("aria-selected", "false");
  const icon = await row.locator(".tile-icon").boundingBox();
  expect(icon).not.toBeNull();
  await page.mouse.move(icon!.x + icon!.width / 2, icon!.y + icon!.height / 2);
  await page.mouse.down();
  try {
    await page.evaluate(() => document.dispatchEvent(new Event("e2e-release-micro-thumbnail")));
    await expect.poll(() => row.locator(".thumbnail-full").evaluate((element) => {
      const image = element as HTMLImageElement;
      return image.complete && image.naturalWidth > 0 && getComputedStyle(image).opacity === "1";
    })).toBe(true);
  } finally {
    await page.mouse.up();
  }
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(preview.locator(".preview-image")).toHaveAttribute("alt", "photo1.jpg");
  await expect.poll(() => preview.locator(".preview-image").evaluate((element) => {
    const image = element as HTMLImageElement;
    return image.complete && image.naturalWidth > 0;
  })).toBe(true);
  if (process.env.CAPTURE_846_THUMBNAIL === "1")
    await page.screenshot({ path: "evidence/846-thumbnail-input-retirement.png" });
});
