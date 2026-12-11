import { expect, type Page, test } from "@playwright/test";

test.skip(({ viewport }) => viewport!.width < 768, "the panel's sidebar is beside the conversation");

const open = async (page: Page, title: string) => {
  await page.goto("/");
  await page.getByRole("link", { name: title }).first().click();
  const panel = page.locator("[data-issue-panel]").filter({ has: page.getByRole("heading", { level: 2, name: title }) });
  await expect(panel).toBeVisible();
  return panel;
};

test("a comment is formatted by keys and the toolbar, previewed, and closes the issue with it", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  const composer = panel.locator("[data-composer]");
  const field = composer.locator("textarea");
  await expect(composer.getByRole("button", { name: "Close issue" })).toBeVisible();
  await field.fill("loud");
  await field.selectText();
  await field.press("ControlOrMeta+b");
  await expect(field).toHaveValue("**loud**");
  await composer.getByRole("button", { name: "Bold (Ctrl+B)" }).click();
  await expect(field).toHaveValue("loud");
  await composer.getByRole("button", { name: "Unordered list (Ctrl+*)" }).click();
  await expect(field).toHaveValue("- loud");
  await field.press("ControlOrMeta+Shift+p");
  await expect(composer.locator(".md li")).toHaveText("loud");
  await composer.getByRole("button", { name: "Write" }).click();
  await expect(field).toBeFocused();
  await expect(composer.getByRole("button", { name: "Close with comment" })).toBeVisible();});

test("a format key is the one the layout sends, wherever it sits on the board", async ({ page }) => {
  const field = (await open(page, "isolate alerting mechanics")).locator("[data-composer] textarea");
  await field.fill("loud");
  await field.selectText();
  await field.dispatchEvent("keydown", { key: "b", code: "KeyN", ctrlKey: true });
  await expect(field).toHaveValue("**loud**");
  await field.fill("loud");
  await field.selectText();
  await field.dispatchEvent("keydown", { key: ">", code: "IntlBackslash", ctrlKey: true, shiftKey: true });
  await expect(field).toHaveValue("> loud");
});

test("Ctrl+K in the comment links its selection, and opens the palette anywhere else", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  const field = panel.locator("[data-composer] textarea");
  const palette = page.getByPlaceholder("views, scopes, workspaces, issues…  (v: s: w: #)");
  await field.fill("site");
  await field.selectText();
  await field.press("ControlOrMeta+k");
  await expect(field).toHaveValue("[site](url)");
  await expect(palette).toHaveCount(0);
  await panel.getByRole("heading", { level: 2, name: "isolate alerting mechanics" }).click();
  await page.keyboard.press("ControlOrMeta+k");
  await expect(palette).toBeVisible();
  await expect(field).toHaveValue("[site](url)");
});

test("b b marks it blocked by an issue picked, and the other end shows it blocking", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  await panel.hover();
  await page.keyboard.press("b");
  await expect(page.locator('[data-slot="key-hint"]')).toContainText("Mark as blocked by");
  await page.keyboard.press("b");
  const search = page.getByPlaceholder("Mark as blocked by…");
  await expect(search).toBeFocused();
  await search.fill("rebrand to explicit");
  await expect(page.getByRole("button", { name: "rebrand to explicit conductor role #23" })).toBeVisible(); // Enter picks what the list holds by then
  await search.press("Enter");
  await page.keyboard.press("Escape");
  await expect(panel.getByRole("link", { name: /#23 rebrand to explicit conductor role/ })).toBeVisible();
  await expect(panel.getByText("No description")).toBeVisible(); // a ref of the blockers is the sidebar's, not the description's
  await panel.getByRole("link", { name: /#23 rebrand to explicit conductor role/ }).click();
  const other = page.locator("[data-issue-panel]").filter({ has: page.getByRole("heading", { level: 2, name: "rebrand to explicit conductor role" }) });
  await expect(other.getByRole("link", { name: /#19 isolate alerting mechanics/ })).toBeVisible();
});

test("Esc on an open key scope closes the scope, not the floating panel the keys were pressed over", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  await panel.hover();
  await page.keyboard.press("b");
  const hint = page.locator('[data-slot="key-hint"]');
  await expect(hint).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(hint).toHaveCount(0);
  await expect(panel).toBeVisible();
});

test("a sidebar head is a menu as a whole, and the labels' prefixes are its sections", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  await panel.getByText("assignees", { exact: true }).click();
  await expect(page.getByPlaceholder("Assign…")).toBeFocused();
  await page.keyboard.press("Escape");
  for (const prefix of ["h", "i", "t"]) await expect(panel.getByRole("button", { name: "Label" }).filter({ hasText: new RegExp(`^${prefix}$`) })).toBeVisible();
  for (const gone of ["importance", "hours", "milestones"]) await expect(panel.getByText(gone, { exact: true })).toHaveCount(0);
  await expect(panel.getByText("parents", { exact: true })).toBeVisible();
});

test("Alt+Shift+P adds a parent, b r an issue it relates to", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  await panel.hover();
  await page.keyboard.press("Alt+Shift+P");
  await expect(page.getByPlaceholder("Add parent…")).toBeFocused();
  await page.keyboard.press("Escape");
  await panel.hover();
  await page.keyboard.press("b");
  await expect(page.locator('[data-slot="key-hint"]')).toContainText("Add relates to");
  await page.keyboard.press("r");
  const search = page.getByPlaceholder("Add relates to…");
  await expect(search).toBeFocused();
  await search.fill("check interactions");
  await search.press("Enter");
  await page.keyboard.press("Escape");
  await expect(panel.getByRole("link", { name: /#28 check interactions around clicking on map/ })).toBeVisible();
});

test("Alt+/ lists every key bound, the issue's among them", async ({ page }) => {
  const panel = await open(page, "isolate alerting mechanics");
  await panel.hover();
  await page.keyboard.press("Alt+/");
  const help = page.getByRole("dialog");
  for (const label of ["Assignees", "Labels", "Set milestone", "Add parent", "Mark as blocked by", "Mark as blocking", "Add relates to", "Quote reply", "New issue"]) await expect(help).toContainText(label);
});
