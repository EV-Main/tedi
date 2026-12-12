import { expect, test } from "@playwright/test";

test("c opens a new issue, its repo suggested from the scope; Create files it and opens it", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("button", { name: /New issue/ })).toBeVisible();
  await page.keyboard.press("c");
  const dialog = page.getByRole("dialog");
  const repo = dialog.getByRole("textbox", { name: "Repo" });
  await repo.fill("review_arch");
  await dialog.getByRole("button", { name: "service-arb/review_archive", exact: true }).click();
  await expect(repo).toHaveValue("service-arb/review_archive");
  await expect(dialog.getByText("parents", { exact: true })).toBeVisible();
  await dialog.getByRole("textbox", { name: "Title" }).fill("filed from the board");
  await dialog.getByRole("button", { name: /^Create/ }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("heading", { level: 2, name: "filed from the board" })).toBeVisible();
});

test("a repo outside the scope is taken as typed, and one nobody can create on is refused", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /New issue/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Repo" }).fill("nobody/nowhere");
  await dialog.getByRole("textbox", { name: "Title" }).fill("lost");
  await dialog.getByRole("button", { name: /^Create/ }).click();
  await expect(page.getByText(/not created/)).toBeVisible();
  await expect(dialog).toBeVisible();
});

test("a repo holding no issue yet is suggested as it is typed", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /New issue/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Repo" }).fill("blank_sl");
  await dialog.getByRole("button", { name: "service-arb/blank_slate", exact: true }).click();
  await expect(dialog.getByRole("textbox", { name: "Repo" })).toHaveValue("service-arb/blank_slate");
});
