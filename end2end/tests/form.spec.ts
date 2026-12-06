import { test, expect } from "@playwright/test";

// Covers the production-hardening UX changes:
//   - form inputs never overflow their card (the "text boxes break" bug), which
//     was caused by the form reusing the code-editor's `.stack` class;
//   - the Hackatime multi-select checkbox dropdown;
//   - a new-project draft surviving a reload.
//
// Requires the mock (E2E_MOCK_HCA=1) with MOCK_MANY_PROJECTS for enough data.

const BASE = process.env.OXIDIZE_BASE_URL ?? "http://localhost:3000";
const enabled = process.env.E2E_MOCK_HCA === "1";

test.describe("dashboard form", () => {
  test.skip(!enabled, "set E2E_MOCK_HCA=1 with the mock provider running");

  async function signInAndConnect(page: import("@playwright/test").Page) {
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("button", { name: "Sign in with Hack Club" }).click();
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });

    const status = page.locator(".hackatime-card .status");
    const connect = page.getByRole("button", { name: "Connect Hackatime" });

    // Wait for the panel to render its real state before deciding anything (it
    // shows "Not connected" pre-hydration).
    await expect(status).toHaveText(/connected/i, { timeout: 15_000 });
    if (!/not connected/i.test(await status.innerText())) {
      return; // already connected; nothing to do
    }

    await expect(connect).toBeVisible({ timeout: 10_000 });
    await connect.click();
    await page.waitForURL(/hackatime=connected/, { timeout: 20_000 });
    await expect(status).toHaveText(/^connected/i, { timeout: 15_000 });
  }

  test("long field values never overflow the form card", async ({ page }) => {
    await page.setViewportSize({ width: 1920, height: 1000 });
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("button", { name: "Sign in with Hack Club" }).click();
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });
    await page.getByRole("button", { name: "New project" }).first().click();

    // Worst cases: a very long unbroken string, and a long unbroken URL.
    await page.getByPlaceholder("Ferris CLI").fill("n".repeat(400));
    await page
      .getByPlaceholder("What does it do? What did you learn?")
      .fill("x".repeat(3000));
    await page
      .getByPlaceholder("https://github.com/you/project")
      .fill("https://github.com/a/" + "b".repeat(400));

    const overflow = await page.evaluate(() => {
      const card = document.querySelector(".form-card")!.getBoundingClientRect();
      const els = Array.from(
        document.querySelectorAll(".form-card input, .form-card textarea, .form-card select"),
      ) as HTMLElement[];
      let worst = 0;
      for (const el of els) {
        worst = Math.max(worst, Math.round(el.getBoundingClientRect().right - card.right));
      }
      return {
        worst,
        docScrollW: document.documentElement.scrollWidth,
        winW: window.innerWidth,
      };
    });
    expect(overflow.worst).toBeLessThanOrEqual(1);
    expect(overflow.docScrollW).toBeLessThanOrEqual(overflow.winW + 1);
  });

  test("Hackatime projects use a multi-select checkbox dropdown", async ({ page }) => {
    await signInAndConnect(page);
    await page.getByRole("button", { name: "New project" }).first().click();

    const trigger = page.locator(".ht-trigger");
    await expect(trigger).toBeVisible();
    await trigger.click();
    await expect(page.locator(".ht-menu")).toBeVisible();

    // Options are checkboxes, one per project.
    const boxes = page.locator(".ht-option input[type=checkbox]");
    expect(await boxes.count()).toBeGreaterThan(1);

    // Search narrows the list.
    const total = await page.locator(".ht-option").count();
    await page.locator(".ht-search").fill("bulk-project-1");
    await expect.poll(async () => page.locator(".ht-option").count()).toBeLessThan(total);
    await page.locator(".ht-search").fill("");
    await expect.poll(async () => page.locator(".ht-option").count()).toBe(total);

    // Ticking several updates the trigger and creates linked chips.
    await boxes.nth(0).check();
    await boxes.nth(1).check();
    await expect(trigger).toContainText("2 selected");

    // The menu closes on Done; the chips remain.
    await page.getByRole("button", { name: "Done" }).click();
    await expect(page.locator(".ht-menu")).toHaveCount(0);
    await expect(page.locator(".fieldset-group .chip")).toHaveCount(2);
  });

  test("an unticked Hackatime project is removed again", async ({ page }) => {
    await signInAndConnect(page);
    await page.getByRole("button", { name: "New project" }).first().click();
    await page.locator(".ht-trigger").click();

    const first = page.locator(".ht-option").first();
    const nameText = (await first.locator(".name").innerText()).trim();
    const box = first.locator("input[type=checkbox]");
    await box.check();
    await expect(page.locator(".fieldset-group .chip", { hasText: nameText })).toHaveCount(1);
    await box.uncheck();
    await expect(page.locator(".fieldset-group .chip", { hasText: nameText })).toHaveCount(0);
  });

  test("a new-project draft survives a reload", async ({ page }) => {
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("button", { name: "Sign in with Hack Club" }).click();
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });
    await page.getByRole("button", { name: "New project" }).first().click();

    await page.getByPlaceholder("Ferris CLI").fill("Half-finished draft");
    await page
      .getByPlaceholder("What does it do? What did you learn?")
      .fill("still writing this");

    // Give the debounce time to flush to localStorage, then reload.
    await page.waitForTimeout(800);
    await page.reload();
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });

    await page.getByRole("button", { name: "New project" }).first().click();
    await expect(page.getByPlaceholder("Ferris CLI")).toHaveValue("Half-finished draft");

    // Cancel discards the draft.
    await page.getByRole("button", { name: "Cancel" }).first().click();
    await page.getByRole("button", { name: "New project" }).first().click();
    await expect(page.getByPlaceholder("Ferris CLI")).toHaveValue("");
  });
});
