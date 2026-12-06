import { test, expect } from "@playwright/test";

// Hydration regression test.
//
// The dashboard's auth gate once branched its *first* render on a "loading"
// flag that was `false` during SSR but `true` during hydration. That made the
// server emit one thing and the client expect another, so Leptos panicked with
// an "expected a text node" hydration error and the whole island went dead.
//
// This test loads /dashboard, lets it hydrate, and fails if any hydration
// error or Rust panic was logged to the console or thrown on the page.

const BASE = process.env.OXIDIZE_BASE_URL ?? "http://localhost:3000";

test("dashboard hydrates without a mismatch", async ({ page }) => {
  const problems: string[] = [];

  page.on("console", (msg) => {
    const text = msg.text();
    if (
      /hydration error/i.test(text) ||
      /hydrat/i.test(text) && /panic|mismatch|expected/i.test(text) ||
      /panicked at/.test(text)
    ) {
      problems.push(text);
    }
  });
  page.on("pageerror", (err) => {
    const text = String(err);
    if (/hydration|panicked|unreachable/i.test(text)) {
      problems.push(text);
    }
  });

  await page.goto(`${BASE}/dashboard`);

  // Give hydration + the post-hydration `current_user` call time to run, and
  // interact so the cursor/magnet listeners are exercised too.
  await page.waitForTimeout(600);
  await page.mouse.move(300, 300);
  await page.waitForTimeout(200);

  // The page must still be alive (a panic leaves it unresponsive).
  await expect(page.locator(".dash")).toBeVisible();

  expect(problems, `hydration problems:\n${problems.join("\n\n")}`).toEqual([]);
});

test("dashboard settles into either the gate or the board after hydration", async ({ page }) => {
  await page.goto(`${BASE}/dashboard`);

  // We aren't signed in in this environment, so once hydration finishes the
  // sign-in gate must appear (not be stuck on the loading skeleton).
  await expect(
    page.getByRole("heading", { name: "Sign in to start" }),
  ).toBeVisible({ timeout: 5000 });
});
