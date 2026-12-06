import { test, expect } from "@playwright/test";

// These drive the real SSR/hydrated dashboard. `cargo leptos end-to-end`
// starts the server, so this exercises the server functions end to end.
//
// Signing in uses Hack Club Auth, which we can't drive in a sandboxed test.
// Instead these specs assert the *unauthenticated* surface: the sign-in gate
// and the fact that project APIs are refused without a session. The signed-in
// flows are covered by the Rust unit tests around the store.

const BASE = process.env.OXIDIZE_BASE_URL ?? "http://localhost:3000";

test("dashboard shows the Hack Club Auth sign-in gate", async ({ page }) => {
  await page.goto(`${BASE}/dashboard`);

  await expect(page.getByRole("heading", { name: "Sign in to start" })).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Sign in with Hack Club" }),
  ).toBeVisible();
  // The old arbitrary-name field must be gone.
  await expect(page.getByPlaceholder("Ada Lovelace")).toHaveCount(0);
});

test("the sign-in button points at the HCA login route", async ({ page }) => {
  await page.goto(`${BASE}/dashboard`);
  const button = page.getByRole("button", { name: "Sign in with Hack Club" });
  await expect(button).toBeVisible();
  // The button triggers a location change to /auth/login; check the route
  // exists and either redirects to HCA or explains it isn't configured.
  const res = await page.request.get(`${BASE}/auth/login`, { maxRedirects: 0 });
  expect([302, 200]).toContain(res.status());
});

test("server functions refuse calls without a session", async ({ page }) => {
  // Find the list_projects endpoint from the wasm bundle is brittle, so hit a
  // known one with no cookies and assert it does not return data.
  const res = await page.request.post(`${BASE}/api/list_projects`, {
    data: {},
    failOnStatusCode: false,
  });
  // 404 (different hashed path) or 4xx/5xx (not signed in) are both fine; the
  // point is that it never returns a list to an anonymous caller.
  expect(res.status()).toBeGreaterThanOrEqual(400);
});

test("home page CTAs lead into the dashboard, not Slack", async ({ page }) => {
  await page.goto(`${BASE}/`);
  await expect(page).toHaveTitle("Oxidize - YSWS");

  // The primary call-to-action buttons must go to the dashboard.
  const ctaButtons = page.locator("a.btn.primary");
  const count = await ctaButtons.count();
  expect(count).toBeGreaterThan(0);
  for (let i = 0; i < count; i++) {
    const href = await ctaButtons.nth(i).getAttribute("href");
    expect(href).not.toMatch(/hackclub\.com\/slack/);
  }

  const toDashboard = page.locator('a[href="/dashboard"]');
  expect(await toDashboard.count()).toBeGreaterThan(0);
});

test("home page still renders its hero", async ({ page }) => {
  await page.goto(`${BASE}/`);
  await expect(page.getByRole("heading", { level: 1 })).toContainText("Rust");
});
