import { expect, type Locator, type Page, test } from "@playwright/test";

/** Copies of each pull request read, numbered past any real one. */
const MANY = 400;
const COPIES = 10000;
const cards = (page: Page) => page.locator('a.font-medium[href*="issue="]');
const search = (page: Page) => page.getByRole("combobox", { name: "Search", exact: true });
/** The numbers of the cards drawn `within`. */
const numbers = (within: Page | Locator) =>
  within.locator('a.font-medium[href*="issue="]').evaluateAll((all) => all.map((a) => Number(a.getAttribute("href")!.match(/issue=[^&]*\/(\d+)/)![1])));

/** Every pull request the board reads comes with `MANY` copies of itself. */
const widen = (page: Page) =>
  page.addInitScript(
    ([many, from]) => {
      const fetched = window.fetch;
      window.fetch = async (input, init) => {
        const url = input instanceof Request ? input.url : String(input);
        const response = await fetched(input, init);
        if (!/\/api\/board$/.test(url) || !response.ok) return response;
        const lines = (await response.text()).trim().split("\n").map((l) => JSON.parse(l));
        for (const line of lines) {
          const read = line.Unit?.[1].Read;
          if (read?.source.holds !== "PullRequests") continue;
          let n = from;
          read.cards = read.cards.flatMap((card: { link: string }) => [card, ...Array.from({ length: many }, () => ({ ...card, link: card.link.replace(/\d+$/, String(n++)) }))]);
        }
        const widened = new Response(lines.map((l) => JSON.stringify(l)).join("\n") + "\n", { headers: response.headers });
        return Object.defineProperty(widened, "url", { value: response.url });
      };
    },
    [MANY, COPIES],
  );

test("a long column draws what its viewport reaches, and the rest as it is scrolled to", async ({ page }) => {
  await widen(page);
  await page.goto("/");
  await expect.poll(async () => (await numbers(page)).some((n) => n >= COPIES)).toBe(true);
  expect((await numbers(page)).length).toBeLessThan(80);

  await page.evaluate((from) => {
    const copy = [...document.querySelectorAll('a.font-medium[href*="issue="]')].find((a) => Number(a.getAttribute("href")!.match(/issue=[^&]*\/(\d+)/)![1]) >= from)!;
    let column = copy.parentElement!;
    while (getComputedStyle(column).overflowY === "visible") column = column.parentElement!;
    column.setAttribute("data-copies", "");
  }, COPIES);
  const column = page.locator("[data-copies]");
  const top = await numbers(column);
  await column.evaluate((c) => c.scrollTo(0, c.scrollHeight));
  await expect.poll(async () => (await numbers(column)).filter((n) => !top.includes(n)).length).toBeGreaterThan(0);
  expect((await numbers(page)).length).toBeLessThan(80);
});

test("pull requests' and closed issues' bodies come once a search reads them", async ({ page, viewport }) => {
  test.skip(viewport!.width < 768, "a phone stacks the view: its cards are no column's");
  const columned = page.locator('[draggable] a.font-medium[href*="issue="]');
  const bodied: boolean[] = [];
  await page.route("**/api/board", (route) => {
    bodied.push(JSON.parse(route.request().postData()!).bodied);
    return route.continue();
  });
  await page.goto("/");
  await expect(cards(page).first()).toBeVisible();
  expect(bodied).not.toContain(true);

  await search(page).fill("prometheus");
  await expect(columned).toHaveCount(1);
  await expect(columned).toHaveText("metrics endpoint for stick rate");
  expect(bodied).toContain(true);
});

test("a view under another's tab draws none of its cards", async ({ page, viewport }) => {
  test.skip(viewport!.width < 768, "a phone shows one tile at a time");
  await page.goto("/");
  const checklist = page.locator('.tl-render-overlay[data-panel="view:Release checklist"]');
  await expect(checklist.locator('a.font-medium[href*="issue="]').first()).toBeVisible();
  await page.locator("aside").getByRole("link", { name: "kanban", exact: true }).click();
  await expect(page.locator('.tl-render-overlay[data-panel="view:kanban"] a.font-medium[href*="issue="]').first()).toBeVisible();
  await expect(checklist.locator("*")).toHaveCount(0);
});
