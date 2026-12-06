import { test, expect } from "@playwright/test";

// Hackatime integration, driven end to end against the mock provider.
//
// Skipped unless E2E_MOCK_HCA=1 (see tests/auth.spec.ts for how to run the mock,
// which also serves the Hackatime endpoints). The app must be started with:
//
//   HACKATIME_CLIENT_ID=ht-client HACKATIME_CLIENT_SECRET=ht-secret \
//   HACKATIME_REDIRECT_URI=http://localhost:3000/hackatime/callback \
//   HACKATIME_BASE=http://127.0.0.1:4310
//
// This is intentionally ONE test. All tests share a single server process and a
// single JSON store, so splitting connect/disconnect across tests makes them
// order-dependent (one test's disconnect clears the next test's token). Keeping
// it in one flow covers connect, verified hours, project suggestions, and
// disconnect deterministically.

const BASE = process.env.OXIDIZE_BASE_URL ?? "http://localhost:3000";
const enabled = process.env.E2E_MOCK_HCA === "1";

test.describe("hackatime", () => {
  test.skip(!enabled, "set E2E_MOCK_HCA=1 with the mock provider running");

  test("connect, verified hours, project suggestions, disconnect", async ({ page }) => {
    // Sign in first (Hackatime connect requires a session).
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("button", { name: "Sign in with Hack Club" }).click();
    await expect(page.getByText("Mock User")).toBeVisible({ timeout: 10_000 });

    const status = page.locator(".hackatime-card .status");
    const connect = page.getByRole("button", { name: "Connect Hackatime" });
    const disconnect = page.getByRole("button", { name: /Disconnect Hackatime/i });

    // Normalise state: disconnect first if a previous run left us connected.
    if (await disconnect.isVisible().catch(() => false)) {
      await disconnect.click();
    }
    await expect(connect).toBeVisible({ timeout: 10_000 });

    // Connect through the mock, which auto-approves and bounces back.
    await connect.click();
    await expect(page.getByText(/Hackatime connected/i)).toBeVisible({ timeout: 10_000 });
    await expect(status).toHaveText(/connected/i);
    // At least the mock's 15h (thing 12h + side-project 3h) are shown. Don't
    // assert an exact total: the mock can run with extra projects
    // (MOCK_MANY_PROJECTS) for other tests.
    await expect(page.getByText(/\d+(\.\d+)?\s*h/).first()).toBeVisible();

    // The project form offers the connected account's real project names, as
    // checkboxes in the multi-select dropdown.
    await page.getByRole("button", { name: "New project" }).first().click();
    await page.locator(".ht-trigger").click();
    const thingRow = page.locator(".ht-option", { hasText: "thing" }).first();
    await expect(thingRow).toBeVisible({ timeout: 10_000 });
    await thingRow.locator("input[type=checkbox]").check();
    await page.getByRole("button", { name: "Done" }).click();
    await expect(page.locator(".fieldset-group .chip", { hasText: "thing" }).first()).toBeVisible();
    // Close the form again.
    await page.getByRole("button", { name: "Cancel" }).first().click();

    // Disconnecting clears it.
    await disconnect.click();
    await expect(connect).toBeVisible({ timeout: 10_000 });
    await expect(status).toHaveText(/not connected/i);
  });
});
