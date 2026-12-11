import { readFileSync } from "node:fs";

import { expect, test } from "@playwright/test";

const MOCK = "/tmp/tedi-e2e-specs/mock-state.json"; // stack.ts's

test("a stored issue that doesn't parse is listed over its chip, and closed on GitHub from there", async ({ page }) => {
  await page.goto("/");
  const chip = page.locator("aside").getByRole("button", { name: "1 issue doesn't parse" });
  await chip.click();
  const floatie = page.getByRole("dialog");
  await expect(floatie.getByText("ev-main/gitops#3")).toBeInViewport();
  await expect(floatie).toContainText("3_-_broken.md");
  await floatie.getByRole("button", { name: "Mend ev-main/gitops#3" }).click();
  const close = page.getByRole("button", { name: "Close as not planned" });
  await expect(close).toBeInViewport();
  await close.click();
  await expect(page.getByText("Closed on GitHub")).toBeVisible();
  await expect(chip).toHaveCount(0);
  const held = JSON.parse(readFileSync(MOCK, "utf8")).issues.find((i: any) => i.repo === "gitops" && i.number === 3);
  expect(held.state).toBe("closed");
});
