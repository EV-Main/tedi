import { defineConfig, devices } from "@playwright/test";

export const PORT = 7361; // the proxy's (stack.ts); the server's the next one

const desktop = { ...devices["Desktop Chrome"], viewport: { width: 1440, height: 900 } };

// Run through the flake, which supplies `@playwright/test` with its pinned browsers.
/** `still`: the store's change stream ends at once, so the network goes idle. `after`: specs that change what GitHub holds, run
 * once the rest are done, as a pull they make moves cards every other spec reads. */
export const config = (testMatch: string, still: boolean, after?: string) =>
  defineConfig({
    testDir: ".",
    fullyParallel: true,
    outputDir: "../out/playwright",
    reporter: [["list"]],
    globalSetup: "./stack.ts",
    metadata: { still },
    use: { baseURL: `http://127.0.0.1:${PORT}`, deviceScaleFactor: 1 },
    projects: [
      { name: "desktop", testMatch, use: desktop },
      { name: "mobile", testMatch, use: { ...devices["Desktop Chrome"], viewport: { width: 390, height: 844 } } },
      ...(after ? [{ name: "github", testMatch: after, dependencies: ["desktop", "mobile"], use: desktop }] : []),
    ],
  });

export default config("{account,chain,drawn,filter,issue,loading,search,share,signed_out,sort,url,workspace}.spec.ts", false, "{create,indicator,unreadable}.spec.ts");
