import { test, expect } from "@playwright/test";

// End-to-end Hack Club Auth login, driven through a mock HCA server.
//
// `cargo leptos end-to-end` does not start the mock, so this test is skipped
// unless the environment points at one:
//
//   cargo run --example mock_hca --features ssr &          # serves :4310
//   HCA_CLIENT_ID=test-client HCA_CLIENT_SECRET=test-secret \
//   HCA_REDIRECT_URI=http://localhost:3000/auth/callback \
//   HCA_BASE_URL=http://127.0.0.1:4310 OXIDIZE_INSECURE_COOKIES=1 \
//   cargo leptos serve &
//   E2E_MOCK_HCA=1 npx playwright test
//
// It exercises the real redirect, the state/nonce cookie, the token exchange,
// RS256 ID-token verification against the mock JWKS, and the resulting session.

const BASE = process.env.OXIDIZE_BASE_URL ?? "http://localhost:3000";
const enabled = process.env.E2E_MOCK_HCA === "1";

test.describe("hack club auth login (mock HCA)", () => {
  test.skip(!enabled, "set E2E_MOCK_HCA=1 with a mock HCA running on :4310");

  test("signs in, lands on the dashboard, and the session survives a reload", async ({ page }) => {
    await page.goto(`${BASE}/dashboard`);
    await expect(page.getByRole("button", { name: "Sign in with Hack Club" })).toBeVisible();

    // Clicking navigates to /auth/login, which (via the mock) bounces straight
    // back to /auth/callback and then /dashboard with a session cookie.
    await page.getByRole("button", { name: "Sign in with Hack Club" }).click();

    // The signed-in header shows the mock user's name.
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByRole("button", { name: "Sign out" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Your projects" })).toBeVisible();

    // The session is a cookie, so it must survive a full reload. (Each test
    // gets a fresh browser context, so this has to live in the same test.)
    await page.reload();
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });
  });

  test("a tampered callback state is rejected", async ({ page, request }) => {
    // Start a login to get a real state cookie.
    const login = await request.get(`${BASE}/auth/login`, { maxRedirects: 0 });
    expect([302, 200]).toContain(login.status());

    // Call the callback with a bogus state and no matching cookie: must not
    // hand out a session.
    const cb = await request.get(`${BASE}/auth/callback?code=x&state=bogus`, {
      maxRedirects: 0,
      failOnStatusCode: false,
    });
    const body = await cb.text();
    expect(body).toMatch(/Login failed|didn't match|invalid or forged|expired/i);
  });
});
