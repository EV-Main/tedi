import { readFileSync } from "node:fs";

import { expect, type Locator, type Page, test } from "@playwright/test";

const bars = (within: Page | Locator) => within.getByRole("progressbar", { name: "Loading" });
const shelf = (page: Page, name: string) => page.locator("aside").getByRole("link", { name, exact: true });
const tile = (page: Page) => page.locator('.tl-render-overlay[data-tile="0"]').filter({ visible: true }).first();
const search = (page: Page) => page.getByRole("combobox", { name: "Search", exact: true });
const cards = (within: Page | Locator) => within.locator('a[href*="issue=service-arb/"]');
const reads = async (bar: Locator, percent: number) => {
  await expect(bar).toHaveText(`${percent}%`);
  await expect(bar).toHaveAttribute("aria-valuenow", String(percent));
};
const percent = async (bar: Locator) => Number(await bar.getAttribute("aria-valuenow"));
/** It goes on as time does, whatever comes. */
const moves = async (bar: Locator) => {
  const was = await percent(bar);
  await expect.poll(() => percent(bar)).toBeGreaterThan(was);
};
const STAGES = ["page", "client", "start", "board", "cards"];
/** What each stage of a load took the last time, in ms. */
const before = (page: Page, took: Record<string, number>) =>
  page.addInitScript((took) => Object.entries(took).forEach(([stage, ms]) => localStorage.setItem(`tedi:took:${stage}`, String(ms))), took);
const sum = (all: number[]) => all.reduce((a, b) => a + b, 0);

type Held = { release(what: "client" | "board", pieces: number): void };

/** The client (in 8 pieces) and the board (a line each) reach the page only as `release` lets them. */
const hold = (page: Page) =>
  page.addInitScript(() => {
    const fetched = window.fetch;
    const released = { client: 0, board: 0 };
    const waiting: (() => void)[] = [];
    Object.assign(window, {
      held: {
        release(what: "client" | "board", pieces: number) {
          released[what] = pieces;
          waiting.splice(0).forEach((go) => go());
        },
      },
    });
    const pieces = (what: "client" | "board", body: Uint8Array) => {
      if (what === "client") return Array.from({ length: 8 }, (_, i) => body.slice(Math.floor((i * body.length) / 8), Math.floor(((i + 1) * body.length) / 8)));
      const all = new TextDecoder().decode(body).trim().split("\n").map((line) => JSON.parse(line));
      const heavy = (window as never as { heavy?: string }).heavy && all.findLast((l) => l.Unit?.[1].Read?.source.holds === (window as never as { heavy: string }).heavy).Unit[1].Read;
      if (heavy) {
        const size = all[0].Part.Head.sizes.find(([s]: [{ repo: string; holds: string }]) => s.repo === heavy.source.repo && s.holds === heavy.source.holds);
        size[1] += 100_000;
        heavy.bytes += 100_000;
      }
      return all.map((line) => new TextEncoder().encode(JSON.stringify(line) + "\n"));
    };
    window.fetch = async (input, init) => {
      const url = input instanceof Request ? input.url : String(input);
      const what = /\.wasm$/.test(url) ? "client" : /\/api\/board$/.test(url) ? "board" : null;
      const response = await fetched(input, init);
      if (!what || !response.ok) return response;
      const all = pieces(what, new Uint8Array(await response.arrayBuffer()));
      if (what === "board") Object.assign(window, { lines: all.map((l) => JSON.parse(new TextDecoder().decode(l))).map((l) => ({ ranks: !!l.Part?.Ranks, bytes: l.Unit?.[1].Read?.bytes ?? 0, repo: l.Unit?.[1].Read?.source.repo, holds: l.Unit?.[1].Read?.source.holds })) });
      let sent = 0;
      const body = new ReadableStream({
        async pull(to) {
          if (sent === all.length) return to.close();
          while (sent >= released[what]) await new Promise<void>((go) => waiting.push(go));
          to.enqueue(all[sent++]);
        },
      });
      return Object.defineProperty(new Response(body, { headers: response.headers }), "url", { value: response.url });
    };
  });
const release = (page: Page, what: "client" | "board", pieces: number) => page.evaluate(([w, n]) => (window as never as { held: Held }).held.release(w as "client", n as number), [what, pieces] as const);

type Line = { ranks: boolean; bytes: number; repo?: string; holds?: "OpenIssues" | "ClosedIssues" | "PullRequests" };
/** The board's lines, as the page is sent them. */
const lines = async (page: Page) => (await page.waitForFunction(() => (window as never as { lines?: Line[] }).lines)).jsonValue() as Promise<Line[]>;
/** Where the last line of those `needed` is. */
const last = (all: Line[], needed: (l: Line) => boolean) => all.findLastIndex(needed);

test("before the client: the page's frame, and how far the load is, going on while the client doesn't come", async ({ page, viewport }) => {
  await before(page, { page: 50, client: 300, start: 100, board: 3000, cards: 300 });
  await page.addInitScript(() => {
    const seen: [boolean, number][] = [];
    Object.assign(window, { seen });
    setInterval(() => {
      const bar = document.querySelector('[role="progressbar"]');
      if (bar) seen.push([!!bar.closest('[data-testid="frame"]'), Number(bar.getAttribute("aria-valuenow"))]);
    }, 5);
  });
  await hold(page);
  await page.goto("/");
  if (viewport!.width >= 768) await expect(page.getByTestId("frame").getByText("tedi")).toBeVisible();
  await moves(bars(page));
  await release(page, "client", 4);
  await moves(bars(page));
  await release(page, "client", 8);
  await expect(page.getByTestId("frame")).toHaveCount(0);
  await expect(bars(page).first()).toBeVisible();

  const seen = (await page.evaluate(() => (window as never as { seen: [boolean, number][] }).seen)).filter(([, p]) => p < 99);
  const handed = seen.findIndex(([framed]) => !framed);
  expect(handed, "the frame's bar, then the view's").toBeGreaterThan(0);
  expect(seen[handed][1], "the view's takes up where the frame's left off").toBeGreaterThanOrEqual(seen[handed - 1][1]);
});

test("each stage a load took is kept, for the next to be guessed by", async ({ page }) => {
  await page.goto("/");
  await expect(cards(page).first()).toBeVisible();
  const took = await page.evaluate((stages) => stages.map((s) => Number(localStorage.getItem(`tedi:took:${s}`))), STAGES);
  for (const ms of took) expect(ms).toBeGreaterThanOrEqual(0);
  expect(sum(took)).toBeGreaterThan(0);
});

test.describe("what waits for the board is the views on screen, each for what it shows", () => {
  test.skip(({ viewport }) => viewport!.width < 768, "the shelves are behind a sheet");
  const openIssues = (l: Line) => l.holds === "OpenIssues";
  const itsPrs = (l: Line) => l.holds === "PullRequests" && l.repo!.startsWith("service-arb/"); // the scope on screen

  test("while the board is on its way, its bar goes on", async ({ page }) => {
    await before(page, { page: 50, client: 300, start: 100, board: 3000, cards: 300 });
    await hold(page);
    await page.goto("/");
    await release(page, "client", 8);
    await moves(bars(tile(page)));
    await moves(bars(tile(page)));
  });

  test("the shelves, the search, the dock and a view's own toolbar are there with none of it, and work", async ({ page }) => {
    await hold(page);
    await page.goto("/");
    await release(page, "client", 8);
    await expect(shelf(page, "kanban")).toBeVisible();
    await expect(search(page)).toHaveValue(/is:pr/);
    await expect(bars(tile(page))).toBeVisible();
    const [t, b] = [(await tile(page).boundingBox())!, (await bars(tile(page)).boundingBox())!];
    expect(Math.abs(b.x + b.width / 2 - (t.x + t.width / 2))).toBeLessThan(2);
    await shelf(page, "Triage desk").click();
    await expect(search(page)).toHaveValue(/is:issue/);
    await expect(bars(tile(page))).toBeVisible();
    await page.getByRole("button", { name: "filter by repo" }).click();
    await expect(page.getByText("Counted once the view is here")).toBeVisible();
  });

  test("a view is drawn behind its loader, which covers it whole", async ({ page }) => {
    await hold(page);
    await page.goto("/");
    await release(page, "client", 8);
    await expect(bars(tile(page))).toBeVisible();
    const heads = tile(page).locator(".cols .tl-tab");
    await expect(heads).not.toHaveCount(0);
    const covered = (e: Element) => {
      const { x, y, width, height } = e.getBoundingClientRect();
      return !e.contains(document.elementFromPoint(x + width / 2, y + height / 2));
    };
    const within = tile(page).locator(".cols :is(.tl-tab, [class*=tl-resize])");
    expect(await within.evaluateAll((all, covered) => all.every(eval(covered)), covered.toString())).toBe(true);
  });

  test("a view of open issues waits for those, whatever else is still to come", async ({ page }) => {
    await hold(page);
    await page.goto("/");
    await release(page, "client", 8);
    const all = await lines(page);
    await shelf(page, "Triage desk").click();
    await expect(search(page)).toHaveValue(/is:issue/);
    const issues = last(all, openIssues) + 1;
    expect(all.findIndex((l) => l.ranks), "ranked as soon as they are read").toBe(issues);
    for (const n of [0.4, 0.8].map((f) => Math.ceil(f * issues))) {
      await release(page, "board", n);
      await expect(bars(tile(page))).toBeVisible();
    }
    await release(page, "board", issues);
    await reads(bars(tile(page)), 99); // all of them here, their ranks not
    await release(page, "board", issues + 1);
    await expect(cards(tile(page)).first()).toBeVisible();
    await expect(bars(tile(page))).toHaveCount(0);
    expect(issues + 1, "the rest is still held").toBeLessThan(all.length);
  });

  test("a view of pull requests waits for its scope's; the backend is told its percentage was off", async ({ page }) => {
    await page.addInitScript(() => Object.assign(window, { heavy: "PullRequests" })); // its last line, weighing most of it
    await hold(page);
    await page.goto("/");
    await release(page, "client", 8);
    const all = await lines(page);
    const end = last(all, itsPrs) + 1;
    for (let n = all.findIndex(itsPrs) + 1; n < end; n++) {
      await release(page, "board", n);
      await expect(bars(tile(page))).toBeVisible();
    }
    await page.waitForTimeout(2000); // nothing coming, the rest is guessed to take longer: more than the 5% a percentage may be off by
    const was = await percent(bars(tile(page)));
    const off = page.waitForRequest(/\/api\/off$/);
    await release(page, "board", end);
    await expect(cards(tile(page)).first()).toBeVisible();
    await expect(bars(tile(page))).toHaveCount(0);

    const told = (await off).postDataJSON();
    expect(told).toMatchObject({ what: "view Release checklist" });
    expect(99 - told.percent).toBeGreaterThan(5);
    expect(Math.abs(told.percent - was), "what its bar showed").toBeLessThanOrEqual(3);
    await expect.poll(() => readFileSync("/tmp/tedi-e2e-specs/server.log", "utf8")).toContain("a view's progress was off");
  });

});

test("tedi's mark is over the bar", async ({ page }) => {
  await hold(page);
  await page.goto("/");
  for (const within of [page.getByTestId("frame"), tile(page)]) {
    const mark = within.locator('[data-slot="logo"]').first();
    await expect(mark).toBeVisible();
    const [m, b] = [(await mark.boundingBox())!, (await bars(within).first().boundingBox())!];
    expect(m.y + m.height).toBeLessThan(b.y);
    expect(m.width).toBeCloseTo(m.height);
    await release(page, "client", 8);
  }
});

/** The board's reads that reach the network, their bodies in order. */
const recorded = (page: Page) =>
  page.addInitScript(() => {
    const fetched = window.fetch;
    const asked: string[] = [];
    Object.assign(window, { asked });
    window.fetch = async (input, init) => {
      const request = new Request(input, init);
      if (/\/api\/board$/.test(request.url)) asked.push(await request.clone().text());
      return fetched(request);
    };
  });
const asked = (page: Page) => page.evaluate(() => (window as never as { asked: string[] }).asked);
const firsts = (all: string[]) => all.filter((b) => JSON.parse(b).held.length === 0);

test("a load reads the board as the last one first read it, asked as soon as the client's bytes are in", async ({ page }) => {
  await page.goto("/");
  await expect(cards(page).first()).toBeVisible();
  await recorded(page);
  await page.reload();
  await expect(cards(page).first()).toBeVisible();
  expect(firsts(await asked(page)), "the guess, which the client took").toHaveLength(1);
});

test("a board asked ahead that the client reads otherwise is not what it shows", async ({ page }) => {
  await page.goto("/");
  await expect(cards(page).first()).toBeVisible();
  const guess = JSON.stringify({ first: ["is:closed"], held: [], bodied: false });
  await page.evaluate((guess) => localStorage.setItem("tedi:board", guess), guess);
  await recorded(page);
  await page.reload();
  await expect(cards(page).first()).toBeVisible();
  expect(firsts(await asked(page)), "the guess, then the client's own").toEqual([guess, expect.not.stringMatching(guess)]);
});

test("while the server hasn't answered, the area says how far the load is", async ({ page }) => {
  let answer!: () => void;
  const answered = new Promise<void>((go) => (answer = go));
  await page.route(/\/api\/setup$/, async (route) => {
    await answered;
    await route.continue();
  });
  await page.goto("/");
  await expect(page.getByTestId("frame")).toHaveCount(0);
  const seen: number[] = [];
  for (let i = 0; i < 12; i++) {
    seen.push(await percent(bars(page)));
    await page.waitForTimeout(150);
  }
  expect(seen, "never back").toEqual(seen.toSorted((a, b) => a - b));
  expect(seen.at(-1), "on as time goes").toBeGreaterThan(seen[0]);
  answer();
  await expect(cards(page).first()).toBeVisible();
});

test("a server not up yet says so, and the board comes once it is", async ({ page }) => {
  let up = false;
  await page.route(/\/api\/setup$/, (route) => (up ? route.continue() : route.fulfill({ status: 500, json: { ServerError: { message: "Backend not ready", code: 500 } } })));
  await page.goto("/");
  await expect(page.getByText("Backend not ready")).toBeVisible();
  up = true;
  await expect(cards(page).first()).toBeVisible();
  await expect(page.getByText("The board didn't load")).toHaveCount(0);
});

test("a load that fails says why, where it would have been", async ({ page }) => {
  await page.route(/\/api\/board$/, (route) => route.fulfill({ status: 500, json: { ServerError: { message: "the store is gone", code: 500 } } }));
  await page.goto("/");
  await expect(tile(page).getByText("The board didn't load")).toBeVisible();
  await expect(bars(page)).toHaveCount(0);
});

test("a board cut short is no board", async ({ page }) => {
  await page.route(/\/api\/board$/, async (route) => {
    const whole = await route.fetch();
    const body = (await whole.text()).split("\n").slice(0, 3).map((l) => l + "\n").join("");
    await route.fulfill({ response: whole, body });
  });
  await page.goto("/");
  await expect(page.getByText("The board didn't load").first()).toBeVisible();
  await page.unrouteAll({ behavior: "ignoreErrors" }); // a later read of it may be under way
});

test("a client that doesn't start says so", async ({ page }) => {
  await page.route(/\.wasm$/, (route) => route.abort());
  await page.goto("/");
  await expect(page.getByRole("alert")).toBeVisible();
});
