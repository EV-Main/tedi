import { expect, type Page, test } from "@playwright/test";

const search = (page: Page) => page.getByRole("combobox", { name: "Search", exact: true });
const offered = (page: Page) => page.getByRole("listbox", { name: "Suggestions" }).getByRole("option");
const picked = (page: Page) => page.getByRole("listbox", { name: "Suggestions" }).locator('[aria-selected="true"]');

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await search(page).fill("");
});

test("a key typed is offered, Tab writes it, and its values follow, the most taken first", async ({ page }) => {
  await search(page).pressSequentially("lab");
  await expect(offered(page).first()).toContainText("label:");
  await search(page).press("Tab");
  await expect(search(page)).toHaveValue("label:");
  const counts = await offered(page).evaluateAll((all) => all.map((o) => Number(o.querySelector("[data-count]")!.textContent)));
  expect(counts).toEqual([...counts].sort((a, b) => b - a));
  await search(page).press("Enter");
  await expect(search(page)).toHaveValue(/^label:\S+ $/);
});

test("a value replaces only its own item, what the clause holds is not offered again, and - stays outside", async ({ page }) => {
  await search(page).pressSequentially("-is:op");
  await expect(offered(page).first()).toHaveText(/^open\d+$/);
  await search(page).press("Enter");
  await expect(search(page)).toHaveValue("-is:open ");
  await search(page).press("Backspace");
  await search(page).pressSequentially(",");
  await expect(offered(page).filter({ hasText: /^open\d+$/ })).toHaveCount(0);
  await expect(offered(page).first()).toBeVisible();
});

test("a word not begun offers every key but picks none: Enter and Escape are the field's", async ({ page }) => {
  await search(page).pressSequentially("is:open ");
  await expect(offered(page).first()).toContainText("repo:");
  await expect(picked(page)).toHaveCount(0);
  await search(page).press("Enter");
  await expect(search(page)).toHaveValue("is:open ");
  await search(page).press("ArrowDown");
  await expect(picked(page)).toHaveCount(1);
  await search(page).press("Escape");
  await expect(offered(page)).toHaveCount(0);
});

test("free text offers nothing", async ({ page }) => {
  await search(page).pressSequentially("crash");
  await expect(offered(page)).toHaveCount(0);
});
