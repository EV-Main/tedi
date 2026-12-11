import { expect, type Page, test } from "@playwright/test";

test.skip(({ viewport }) => viewport!.width < 768, "the order is in a popover");

const strip = (page: Page) => page.getByRole("group", { name: "Sort", exact: true });
const labels = (page: Page) => strip(page).locator("[draggable=true]");
const add = async (page: Page, key: string) => {
  await strip(page).getByRole("button", { name: "Add a sort key" }).click();
  await strip(page).getByRole("button", { name: key, exact: true }).click();
};
const search = (page: Page) => page.getByRole("combobox", { name: "Search", exact: true });
const script = (page: Page) => page.getByRole("textbox", { name: "Lens script", exact: true });
const lens = (page: Page) => page.getByRole("region", { name: "Lens script" });
const count = (page: Page) => lens(page).locator("[data-count]");
const cards = (page: Page) => page.locator("[draggable=true] > div").locator('a.font-medium[href*="issue="]');
const shown = (page: Page) => cards(page).evaluateAll((all) => all.map((a) => a.getAttribute("href")));
const triage = async (page: Page) => {
  await page.goto("/");
  await page.locator("aside").getByRole("link", { name: "Triage desk", exact: true }).click();
  await expect(labels(page)).toHaveText(["importance ↓"]);
  await page.getByRole("button", { name: "The lens script: keep cards, compute sort keys" }).click();
};
const filters = (page: Page) => page.getByRole("button", { name: "Filters", exact: true });

test("a lens saved as a filter comes back whole once applied", async ({ page }) => {
  await triage(page);
  await search(page).fill("is:open");
  await add(page, "created");
  await lens(page).getByRole("button", { name: /def keep\(c\)/ }).click();
  const kept = await script(page).inputValue();
  expect(kept).toContain("def keep(c):");

  await filters(page).click();
  await page.getByRole("button", { name: "Save this lens as a filter…" }).click();
  await page.getByPlaceholder("name this filter").fill("open bugs");
  await page.getByPlaceholder("name this filter").press("Enter");
  await expect(page.getByText("Saved the lens as open bugs")).toBeVisible();

  await search(page).fill("");
  await strip(page).getByRole("button", { name: "Drop created" }).click();
  await script(page).fill("");
  await expect(labels(page)).toHaveText(["importance ↓"]);
  await expect(script(page)).toHaveValue("");

  await filters(page).click();
  await page.getByRole("button", { name: /^open bugs/ }).click();
  await expect(search(page)).toHaveValue("is:open");
  await expect(labels(page)).toHaveText(["importance ↓", "created ↓"]);
  await expect(script(page)).toHaveValue(kept);
});

test("a keep narrows the cards and says how many it keeps; one failing shows none, and says where", async ({ page }) => {
  await triage(page);
  await script(page).fill("def keep(c):\n    return False\n");
  await expect(count(page)).toHaveText(/^keeps 0 of \d+$/);
  await expect(cards(page)).toHaveCount(0);

  await script(page).fill('def keep(c):\n    return int(c["link"].split("/")[-1]) % 2 == 0 or "t:bug" in c["labels"]\n');
  await expect(count(page)).toHaveText(/^keeps [1-9]\d* of \d+$/);
  const [some, all] = (await count(page).textContent())!.match(/\d+/g)!.map(Number);
  expect(some).toBeLessThan(all);

  await script(page).fill("def keep(c):\n    return 1\n");
  await expect(count(page)).toHaveText("fails · no cards shown");
  await expect(lens(page).getByRole("alert")).toContainText("keep gave 1");
  await expect(cards(page)).toHaveCount(0);
});

test("an fn: key orders as the script computes it", async ({ page }) => {
  await triage(page);
  await script(page).fill('def num(c):\n    return int(c["link"].split("/")[-1])\n');
  await add(page, "number");
  await strip(page).getByRole("button", { name: "Drop importance" }).click();
  await expect(labels(page)).toHaveText(["number ↑"]);
  await expect.poll(async () => (await shown(page)).length).toBeGreaterThan(1);
  const byNumber = await shown(page);

  await add(page, "fn:num");
  await strip(page).getByRole("button", { name: "Drop number" }).click();
  await expect(labels(page)).toHaveText(["ƒ num ↑"]);
  await expect.poll(() => shown(page)).toEqual(byNumber);

  await labels(page).nth(0).getByRole("button", { name: /^fn:num/ }).click();
  await expect(labels(page)).toHaveText(["ƒ num ↓"]);
  await expect.poll(() => shown(page)).not.toEqual(byNumber);
});
