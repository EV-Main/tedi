import { expect, type Page, test } from "@playwright/test";

const palette = (page: Page) => page.getByPlaceholder("views, scopes, workspaces, issues…  (v: s: w: #)");

test.skip(({ viewport }) => viewport!.width < 768, "the shelves are behind a sheet");

test("the account menu opens on screen, naming the GitHub it is connected as and offering another", async ({ page }) => {
  await page.goto("/");
  await page.locator("aside").getByRole("button", { name: "Account" }).click();
  await expect(page.getByText("Connected as @mock_user")).toBeInViewport();
  const other = page.getByRole("menuitem", { name: "Switch account" });
  await expect(other).toBeInViewport();
  await expect(other).toHaveAttribute("href", /\/auth\/login\/github$/);
});

test("a viewer's GitHub is whom they signed in as: what it reaches is theirs, and goes when they sign out", async ({ page }) => {
  await page.goto("/");
  const account = page.locator("aside").getByRole("button", { name: "Account" });
  await account.click();
  await expect(page.getByText("Connected as @mock_user")).toBeVisible();
  await expect(page.getByRole("group", { name: "Reached" })).toContainText("service-arb");
  await page.keyboard.press("Escape");

  await page.keyboard.press("Control+k");
  await palette(page).fill("stick rate stats");
  await expect(page.getByText("#46 stick rate stats")).toBeVisible();
  await page.reload();

  await account.click();
  await page.getByRole("menuitem", { name: "Sign out" }).click();
  await expect(page.locator("aside").getByRole("button", { name: "Sign in" })).toBeVisible();
  await page.keyboard.press("Control+k");
  await palette(page).fill("stick rate stats");
  await expect(page.getByText("#46 stick rate stats")).toHaveCount(0);
});
