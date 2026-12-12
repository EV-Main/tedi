import { readFileSync, writeFileSync } from "node:fs";

import { expect, type Page, test } from "@playwright/test";

test.describe.configure({ mode: "serial" }); // they edit the one GitHub every test reads

const MOCK = "/tmp/tedi-e2e-specs/mock-state.json"; // stack.ts's
const LATER = "2026-11-23T11:00:00Z"; // past the seed, before the mock's clock
const LATEST = "2026-11-23T11:30:00Z"; // a pull asks only for what moved past what it holds
const PULLED = { timeout: 20_000 }; // a whole account's pull, in a debug build

const tab = (page: Page, panel: string) => page.locator(`.tl-tab[data-panel="${panel}"]`);
const badge = (page: Page, panel: string) => tab(page, panel).locator("[data-badge]");
const edit = async (page: Page, edit: unknown) => {
  const kept = await page.request.post("/api/library/edit", { data: { edit } });
  expect(kept.ok(), await kept.text()).toBe(true);
};
/** GitHub, as somebody else changed it; the board hears of it as a pull's tick. */
const github = async (page: Page, change: (state: any) => void) => {
  const state = JSON.parse(readFileSync(MOCK, "utf8"));
  change(state);
  writeFileSync(MOCK, JSON.stringify(state));
  expect((await page.request.post("/api/refresh", { data: {} })).ok()).toBe(true);
};
/** A workspace of one tile: `kanban`, with each of `views` as a tab behind it. */
const behind = async (page: Page, views: { name: string; group_by: string; logic: string }[], scope = "repo:service-arb/*,ev-estate/*") => {
  await page.goto("/");
  for (const view of views) await edit(page, { Keep: { View: { shown: ["repo", "number"], ...view } } });
  const cell = { group: { id: 0, tabs: ["view:kanban", ...views.map((v) => `view:${v.name}`)], active: 0 }, x: 0, y: 0, w: 64, h: 40, desired_w: null, desired_x: null, desired_h: null, rank: 0 };
  const layout = JSON.stringify({ version: 5, grid: { cells: [cell], floats: [], state: "Settled", next_group_id: 1 } });
  const workspace = { tiles: { Md: layout, Xl: layout }, lens: { scope, search: "is:open", sort: "importance" } };
  await edit(page, { Keep: { Workspace: { name: "signals", workspace } } });
  await edit(page, { Open: "signals" });
  await page.goto("/");
  await expect(tab(page, "view:kanban")).toBeVisible();
};

test("a view behind another tab counts what waits for review, and counts anew as a pull brings more", async ({ page }) => {
  await behind(page, [{ name: "Reviews", group_by: "state:pull_requests", logic: 'def on_changed(ctx):\n    ctx.badge(len(ctx.cards("state:pull_requests/review")))\n' }], "repo:ev-estate/*"); // what a pull moves elsewhere stays out of it
  await expect(tab(page, "view:Reviews")).toBeVisible();
  await expect(badge(page, "view:Reviews")).toHaveCount(0);
  const opened = (number: number, state: string, at: string) => (github: any) =>
    github.pull_requests.push({ owner: "ev-estate", repo: "site", pr: { number, title: `photos, part ${number}`, body: "", state, author: "valeratrades", assignees: [], labels: [], closes: [], updated_at: at, closed_at: null } });
  await github(page, opened(90, "open", LATER));
  await expect(badge(page, "view:Reviews")).toHaveText("1", PULLED);
  await github(page, (state) => {
    opened(91, "open", LATEST)(state);
    opened(92, "draft", LATEST)(state);
  });
  await expect(badge(page, "view:Reviews")).toHaveText("2", PULLED);
});

test("what was assigned to me since I last looked is counted until the view is on screen, and stays seen", async ({ page }) => {
  const logic = [
    "def on_seen(ctx):",
    '    ctx.remember([c["link"] for c in ctx.cards("assignee:@me")])',
    "def on_changed(ctx):",
    "    seen = ctx.memo or []",
    '    ctx.badge(len([c for c in ctx.cards("assignee:@me") if c["link"] not in seen]))',
    "",
  ].join("\n");
  await behind(page, [{ name: "Mine", group_by: "state:kanban", logic }]);
  await expect(badge(page, "view:Mine")).toHaveCount(0);
  await github(page, (state) => {
    const issue = state.issues.find((i: any) => i.owner === "ev-estate" && i.repo === "site" && i.number === 3);
    issue.assignees = ["mock_user"];
    issue.assignees_timestamp = LATER;
  });
  await expect(badge(page, "view:Mine")).toHaveText("1", PULLED);

  await tab(page, "view:Mine").click();
  await expect(badge(page, "view:Mine")).toHaveCount(0);
  await tab(page, "view:kanban").click();
  await expect(badge(page, "view:Mine")).toHaveCount(0);
  await page.waitForTimeout(1500); // past the autosave
  await page.reload();
  await expect(tab(page, "view:kanban")).toBeVisible();
  await page.waitForTimeout(500); // the view's logic ran
  await expect(badge(page, "view:Mine")).toHaveCount(0);
});

test("a box's badge is on its column's tab", async ({ page }) => {
  await behind(page, [{ name: "Lanes", group_by: "state:pull_requests", logic: 'def on_changed(ctx):\n    ctx.badge(True, box="review")\n' }]);
  await tab(page, "view:Lanes").click();
  await expect(badge(page, "col:review")).toHaveText("●");
  await expect(badge(page, "col:draft")).toHaveCount(0);
  await expect(badge(page, "view:Lanes")).toHaveCount(0);
});

test("a script that never ends is cut short, and its tab says so", async ({ page }) => {
  await behind(page, [{ name: "Runaway", group_by: "state:kanban", logic: "def on_changed(ctx):\n    for i in range(1000000000):\n        pass\n" }]);
  await expect(badge(page, "view:Runaway")).toHaveText("!");
  await expect(badge(page, "view:Runaway")).toHaveAttribute("title", /ticks/);
});
