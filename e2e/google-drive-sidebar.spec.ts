/** #2056: a discovered Linux Google Drive mount appears under Cloud & Remote
 * (reverting the #731 omission) and opens its mount root. */
import fs from "node:fs";
import { test, expect } from "./fixtures";
import { HOME_URL, waitForEntries } from "./helpers";
import type { MockControl } from "../src/lib/api/mock-control";
import type { Drive } from "../src/lib/api/drives";

type Fixture = { __mockControl?: MockControl };
// Recorded through the production rclone parser (drives.rs keeps it in sync).
const [google, remote] = JSON.parse(fs.readFileSync("tests/fixtures/sidebar-cloud-mounts.json", "utf8")) as Drive[];
const usb = { name: "USB Backup", path: "/media/user/USB_DRIVE", kind: "removable" as const };
const proof = "screenshots/fix/show-google-drive-sidebar-linux";

test("a discovered Google Drive mount is listed under Cloud & Remote and opens its root", async ({ page }) => {
  await page.addInitScript((drives) => {
    ((window as unknown as Fixture).__mockControl ??= {}).linuxVolumes = drives;
  }, [google, usb, remote]);
  await page.goto(HOME_URL);
  await waitForEntries(page);
  const drive = (name: string) => page.locator(".drive-item").filter({ hasText: name });
  await expect(page.getByRole("button", { name: "Cloud & Remote" })).toBeVisible();
  await expect(drive("Google Drive")).toHaveCount(1);
  // #2206: an rclone remote named "gdrive" only repeated the row's name.
  await expect(drive("Google Drive").locator(".drive-detail")).toHaveCount(0);
  await expect(drive("Documents")).toBeVisible();
  // #2499: non-Google rclone mounts show only their mount name, no remote detail.
  await expect(drive("Documents").locator(".drive-detail")).toHaveCount(0);
  await expect(drive("USB Backup")).toBeVisible();
  await page.screenshot({ animations: "disabled", path: `${proof}/linux-sidebar-google-drive.png` });

  await drive("Google Drive").click();
  await expect(page.locator(`.entry-item[data-path="${google.path}/My Drive"]`)).toBeVisible();

  // A discovery refresh keeps the row alongside the refreshed remote.
  await page.evaluate(({ google, usb, remote }) => {
    ((window as unknown as Fixture).__mockControl ??= {}).linuxVolumes = [google, usb, { ...remote, name: "Remote refreshed" }];
  }, { google, usb, remote });
  await expect(drive("Remote refreshed")).toBeVisible();
  await expect(drive("Google Drive")).toHaveCount(1);
});

test("Google Drive alone still gets a Cloud & Remote section", async ({ page }) => {
  await page.addInitScript((drives) => {
    ((window as unknown as Fixture).__mockControl ??= {}).linuxVolumes = drives;
  }, [google, usb]);
  await page.goto(HOME_URL);
  await waitForEntries(page);
  await expect(page.getByRole("button", { name: "Cloud & Remote" })).toBeVisible();
  await expect(page.locator(".drive-item").filter({ hasText: "Google Drive" })).toHaveCount(1);
});
