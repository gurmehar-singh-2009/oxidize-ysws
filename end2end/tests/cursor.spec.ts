import { test, expect } from "@playwright/test";

// Regression test for the bug where the Ferris cursor didn't work on
// /dashboard: the .cursor element used to live only inside the home page, so
// fx.js had nothing to attach to. It now lives in the app shell, which means
// it must be present and active on every route.

test("ferris cursor is present and active on the dashboard", async ({ page }) => {
  await page.goto(`${process.env.OXIDIZE_BASE_URL ?? "http://localhost:3000"}/dashboard`);

  await expect(page.locator(".cursor")).toHaveCount(1);

  await page.mouse.move(420, 320);

  // fx.js adds these classes on the first pointermove once it has taken over.
  await expect(page.locator("html")).toHaveClass(/fx-ferris-cursor/);
  await expect(page.locator("html")).toHaveClass(/fx-mouse/);

  // Poll instead of sleeping: the 0.2s opacity transition may still be running
  // when the first sample is taken, especially under parallel test load.
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const node = document.querySelector(".cursor") as HTMLElement | null;
          if (!node) return null;
          const cs = getComputedStyle(node);
          return {
            opacity: cs.opacity,
            bgImage: cs.backgroundImage,
            translate: node.style.translate,
          };
        }),
      { timeout: 5000 },
    )
    .toEqual(
      expect.objectContaining({
        opacity: "1",
        bgImage: expect.stringContaining("ferris"),
      }),
    );
});
