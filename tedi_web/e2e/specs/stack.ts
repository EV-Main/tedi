import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import http from "node:http";

import type { FullConfig } from "@playwright/test";

import { PORT } from "./playwright.config";

const here = new URL("..", import.meta.url).pathname;
const SERVER = PORT + 1;
const HOME = "/tmp/tedi-e2e-specs";
const VIEWERS = 128; // more than a run has tests: none is signed in as anew with its tab still open, and the library's counts of viewers hold still
const FRESH = 64; // the viewers a test names `fresh-…` itself, keeping no library and reaching nothing
/** Viewer `n`'s GitHub id (`n` past `VIEWERS`: a fresh one's): one of the stand-in's people, each reaching the team's repos. */
const id = (n: number) => 1000 + n;
/** The seeded viewers are all `mock_user`, whom the seed's issues name; a fresh one is someone of their own. */
const login = (n: number) => (n < VIEWERS ? "mock_user" : `viewer-${n}`);

const read = (name: string) => JSON.parse(readFileSync(`${here}libraries/${name}.json`, "utf8"));

/** `tok-team`'s repos (seed/state.json): what each viewer's GitHub reaches, as last pulled. */
const TEAM = ["ev-estate/deeds", "ev-estate/site", "ev-main/.github", "ev-main/devops", "ev-main/gitops", "service-arb/emulate_phone_cam", "service-arb/playbook", "service-arb/remote_reviews_automations", "service-arb/review_archive", "service-arb/site_conductor"];

/** A whole sign-in with the board's stand-in GitHub, as viewer `n`: the session it opens. */
async function signIn(n: number): Promise<string> {
  const at = `http://127.0.0.1:${SERVER}`;
  const step = async (url: string, cookie = "") => {
    const res = await fetch(url.startsWith("http") ? url : at + url, { redirect: "manual", headers: { cookie } });
    const cookies = Object.fromEntries(res.headers.getSetCookie().map((c) => c.split(";")[0].split("=") as [string, string]));
    return { location: res.headers.get("location")!, cookies, status: res.status };
  };
  if ((await fetch(`${at}/github/stand-in/next/${id(n)}`, { method: "POST" })).status !== 204) throw new Error(`viewer ${n} is none of the stand-in's people`);
  const out = await step("/auth/login/github");
  const back = await step(out.location);
  const landed = await step(back.location.replace(`:${PORT}/`, `:${SERVER}/`), `tedi_oauth_tx=${out.cookies.tedi_oauth_tx}`); // past the proxy, which would sign it in again
  if (!landed.cookies.tedi_session) throw new Error(`viewer ${n}'s sign-in opened no session (${landed.status})`);
  return landed.cookies.tedi_session;
}

/** The seeded board, built as the sources are, behind a proxy signing each browser context in with GitHub as a viewer of
 * its own, reaching the team's repos. */
export default async function stack({ metadata }: FullConfig) {
  const env = { ...process.env, E2E_HOME: HOME, E2E_PORT: String(SERVER), E2E_RESEED: "1", E2E_REBUILD: "1" };
  const seal = `${here}.bundle/seal.key`;
  mkdirSync(`${here}.bundle`, { recursive: true }); // a fresh checkout has no bundle yet
  writeFileSync(seal, Buffer.alloc(32, 7).toString("base64"));
  const args = ["--origin", `http://127.0.0.1:${PORT}`, "--seal-key", seal];
  execFileSync(`${here}serve.sh`, args, { env, stdio: ["ignore", 2, 2] });

  // the viewers are people the mock's GitHub knows, which the stand-in reads as the server starts: served anew over them
  const state = JSON.parse(readFileSync(`${HOME}/mock-state.json`, "utf8"));
  for (let n = 0; n < VIEWERS + FRESH; n++) state.tokens[`tok-viewer-${n}`] = { id: id(n), login: login(n), repos: n < VIEWERS ? TEAM : [] };
  writeFileSync(`${HOME}/mock-state.json`, JSON.stringify(state));
  execFileSync(`${here}serve.sh`, ["stop"], { env });
  execFileSync(`${here}serve.sh`, args, { env: { ...env, E2E_RESEED: "", E2E_REBUILD: "" }, stdio: ["ignore", 2, 2] });

  const library = read("04-workspace");
  library.workspaces["Release week"].tiles.Sm = read("06a-mobile").workspaces["Phone: inbox"].tiles.Sm;
  const dir = `${HOME}/data/tedi/web`;
  mkdirSync(dir, { recursive: true });
  const sign = (n: number) => writeFileSync(`${dir}/${id(n)}.json`, JSON.stringify(library));
  for (let n = 0; n < VIEWERS; n++) sign(n);
  const scopes: Record<string, { listed: string[]; outcome: null }> = {};
  for (const repo of TEAM) (scopes[repo.split("/")[0]] ??= { listed: [], outcome: null }).listed.push(repo);
  mkdirSync(`${dir}/accounts`, { recursive: true });
  // as last pulled, so a sign-in pulls nothing anew: a pull moves cards every spec reads
  for (let n = 0; n < VIEWERS + FRESH; n++) writeFileSync(`${dir}/accounts/${id(n)}.json`, JSON.stringify({ login: login(n), scopes: n < VIEWERS ? scopes : {} }));

  const sessions = new Map<number, Promise<string>>();
  let signing = Promise.resolve(""); // one at a time: the stand-in signs in whoever was named last
  const session = (n: number) => {
    if (!sessions.has(n)) sessions.set(n, (signing = signing.then(() => signIn(n))));
    return sessions.get(n)!;
  };
  let next = 0;
  const freshly = new Map<string, number>();
  const proxy = http.createServer(async (req, res) => {
    if (metadata.still && /^\/api\/changes/.test(req.url!)) return void res.writeHead(200, { "content-type": "text/event-stream" }).end('data: "Board"\n\n'); // read once
    let viewer = /(?:^|; )viewer=([\w-]+)/.exec(req.headers.cookie ?? "")?.[1]; // a test's own has no library until it edits one
    const fresh = viewer === undefined;
    if (viewer === undefined) {
      const n = next++ % VIEWERS;
      sign(n);
      viewer = String(n);
    }
    if (!/^\d+$/.test(viewer) && !freshly.has(viewer)) freshly.set(viewer, VIEWERS + (freshly.size % FRESH));
    const n = freshly.get(viewer) ?? Number(viewer);
    const cookie = [req.headers.cookie, `tedi_session=${await session(n)}`].filter(Boolean).join("; ");
    const up = http.request({ port: SERVER, path: req.url, method: req.method, headers: { ...req.headers, cookie } }, (r) => {
      res.writeHead(r.statusCode!, { ...r.headers, ...(fresh ? { "set-cookie": `viewer=${viewer}; Path=/` } : {}) });
      r.pipe(res);
    });
    up.on("error", () => res.destroy());
    res.on("close", () => up.destroy()); // a closed page's change stream
    req.pipe(up);
  });
  await new Promise<void>((on) => proxy.listen(PORT, "127.0.0.1", on));
  return () => {
    proxy.closeAllConnections();
    proxy.close();
    execFileSync(`${here}serve.sh`, ["stop"], { env });
  };
}
