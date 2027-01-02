/**
 * The built UI in a real browser against `mnemosyne-web` on a real dump.
 *
 *   bun run build
 *   cargo build --manifest-path ../tauri/session-ops/Cargo.toml --bin mnemosyne-web
 *   DUMP=heap.hprof OBJECTS=54,059 MNEMOSYNE_WEB=path/to/mnemosyne-web bun run test:browser
 *
 * Needs Google Chrome. SCREENSHOT=file.png keeps a picture of the old dashboard.
 *
 * The second test needs BIG, a dump that takes many seconds to open (1 GB), and
 * BIG_OBJECTS, its object count as the dashboard writes it.
 * PROGRESS_SCREENSHOT and CANCELLED_SCREENSHOT keep pictures.
 *
 * The third test takes DUMP again, and FAILED_SCREENSHOT keeps a picture.
 *
 * The fourth takes DUMP again, and ENRICH_SCREENSHOT keeps a picture.
 *
 * The fifth takes DUMP and HUB, the id of an object with more than 100
 * referrers, with HUB_REFERRERS, their number as the page writes it.
 * HUB_SCREENSHOT keeps a picture.
 *
 * The sixth takes DUMP and OBJECTS again, and QUERY_SCREENSHOT keeps a
 * picture.
 *
 * The seventh takes DUMP, OBJECTS and MNEMOSYNE_CLI, the release CLI, and
 * RUN_QUERY_SCREENSHOT keeps a picture of the app it called from.
 *
 * The eighth takes DUMP, OBJECTS and MNEMOSYNE_CLI, for a dump of 863 classes
 * (generated-compressed.hprof); WORKBENCH_SCREENSHOT keeps a dark and a light
 * picture.
 *
 * The ninth takes DUMP, OBJECTS, MNEMOSYNE_CLI and MAT_DUMP, MAT's test dump
 * mat/sun_jdk6_18_x64.hprof; TABLE_SCREENSHOT keeps pictures.
 *
 * The tenth takes DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI, for
 * generated-compressed.hprof; MENU_SCREENSHOT keeps pictures.
 *
 * The fifteenth takes DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI, for
 * generated-compressed.hprof; OVERVIEW_SCREENSHOT keeps pictures.
 *
 * The one of the inspector takes DUMP (generated-compressed.hprof), OBJECTS,
 * MNEMOSYNE_WEB and MNEMOSYNE_CLI; INSPECTOR_SCREENSHOT keeps pictures.
 *
 * The one of copying takes DUMP (generated-compressed.hprof), MNEMOSYNE_WEB and
 * MNEMOSYNE_CLI; COPY_SCREENSHOT keeps a picture.
 *
 * The one of choosing a heap takes TWO_HEAPS (two-heaps.hprof), DUMP,
 * MNEMOSYNE_WEB and MNEMOSYNE_CLI; HEAPS_SCREENSHOT keeps pictures.
 *
 * HOME_SCREENSHOT keeps a picture of Home after the first test went back to it.
 */
import { expect, test } from "bun:test";
import { networkInterfaces } from "node:os";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { connect } from "node:net";
import { request } from "node:http";
import { chromium, type Page } from "playwright-core";
import { count, sharePercent, sizeCell } from "../src/workbench/format";

const { DUMP, OBJECTS, MNEMOSYNE_WEB, SCREENSHOT } = process.env;
const { BIG, BIG_OBJECTS, PROGRESS_SCREENSHOT, CANCELLED_SCREENSHOT } = process.env;

const CLOSED = "The previous heap was closed; no heap is open.";

function status(url: URL, path: string, headers: Record<string, string>): Promise<number> {
  return new Promise((done, fail) => {
    request(
      { host: url.hostname, port: url.port, path, method: path.startsWith("/invoke/") ? "POST" : "GET", headers },
      (response) => {
        response.resume();
        done(response.statusCode ?? 0);
      },
    )
      .on("error", fail)
      .end("{}");
  });
}

/** An opened heap lands in the workbench. */
async function inWorkbench(page: Page, timeout = 60_000) {
  await page.waitForURL("**/workbench", { timeout });
}

/** The pages not yet replaced are a link away from the workbench. */
async function openOldViews(page: Page, timeout?: number) {
  await inWorkbench(page, timeout);
  await page.getByRole("link", { name: "Old views" }).click();
  await page.waitForURL("**/dashboard**");
}

/** The commands the page has sent, without those the inspector makes for itself. */
function watchCommands(page: Page): () => string[] {
  const sent: { command: string; body: string }[] = [];
  const inspected = new Set<string>();
  page.on("request", (request) => {
    const command = request.url().split("/invoke/")[1];
    if (command) sent.push({ command, body: request.postData() ?? "" });
  });
  page.on("response", async (response) => {
    if (!response.request().postData()?.includes('"object_info"')) return;
    const id = /"resultId":"([^"]+)"/.exec(await response.text().catch(() => ""))?.[1];
    if (id) inspected.add(id);
  });
  return () =>
    sent
      .filter(({ body }) => !body.includes('"object_info"') && ![...inspected].some((id) => body.includes(`"${id}"`)))
      .map(({ command }) => command);
}

test("the local server serves the UI on a real dump, to its token only", async () => {
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB) {
    throw new Error("set DUMP, OBJECTS and MNEMOSYNE_WEB");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    expect(url.hostname).toBe("127.0.0.1");
    const token = url.searchParams.get("token") ?? "";
    const wrong = token.replace(/./, (c) => (c === "0" ? "1" : "0"));

    const command = "/invoke/take_startup_heap_file";
    const own = { "x-mnemosyne-token": token };
    expect(await status(url, command, own)).toBe(200);
    expect(await status(url, command, {})).toBe(401);
    expect(await status(url, command, { "x-mnemosyne-token": wrong })).toBe(401);
    expect(await status(url, command, { cookie: `mnemosyne_token_${url.port}=${token}` })).toBe(401);
    expect(await status(url, command, { ...own, origin: "http://evil.example" })).toBe(403);
    expect(await status(url, command, { ...own, host: `evil.example:${url.port}` })).toBe(403);
    expect(await status(url, "/", {})).toBe(401);
    expect(await status(url, `/?token=${wrong}`, {})).toBe(401);
    expect(await status(url, `/../Cargo.toml?token=${token}`, {})).toBe(404);

    const outside = Object.values(networkInterfaces())
      .flatMap((addresses) => addresses ?? [])
      .find((address) => address.family === "IPv4" && !address.internal);
    expect(outside).toBeDefined();
    const reached = await new Promise<boolean>((done) => {
      const socket = connect({ host: outside!.address, port: Number(url.port), timeout: 2000 });
      socket.on("connect", () => (socket.destroy(), done(true)));
      socket.on("timeout", () => (socket.destroy(), done(false)));
      socket.on("error", () => done(false));
    });
    expect(reached).toBe(false);

    // Progress comes in the same response, ahead of the answer.
    const call = (name: string, args: unknown) =>
      fetch(`${url.origin}/invoke/${name}`, {
        method: "POST",
        headers: { "x-mnemosyne-token": token },
        body: JSON.stringify(args),
      }).then(async (response) => (await response.text()).trim().split("\n"));
    const picked = JSON.parse((await call("pick_heap_file", {}))[0]!).ok;
    const context = { workspaceId: "test", revision: 1, operationId: "open-1" };
    const lines = await call("load_heap_from_source", { sourceId: picked.sourceId, context });
    expect(lines.length).toBeGreaterThan(1);
    expect(JSON.parse(lines[0]!).progress.kind).toBe("open");
    expect(JSON.parse(lines.at(-1)!).ok.data.displayName).toBe(picked.displayName);
    // Only files beside the dump are read.
    expect((await call("map_to_code", { className: "a.B", projectRoot: "/" }))[0]).toContain(
      "not under the directory",
    );

    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("console", (message) => {
      // The app has no favicon; Chrome asks for one all the same.
      const at = message.location().url;
      if (message.type() === "error" && !at.endsWith("/favicon.ico")) {
        errors.push(`${message.text()} ${at}`);
      }
    });
    const commands: string[] = [];
    page.on("request", (sent) => sent.url().includes("/invoke/") && commands.push(sent.url().split("/invoke/")[1]!));

    // The dump opens by itself and the dashboard counts its objects.
    await page.goto(url.href);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });
    if (SCREENSHOT) {
      await page.screenshot({ path: resolve(SCREENSHOT), fullPage: true });
    }
    // A query runs on the loaded dump.
    await page.getByText("OQL Lab").click();
    await page.getByRole("button", { name: "Run Query" }).click();
    await page.getByRole("button", { name: /^Inspect object 0x/ }).first().waitFor();

    // Going to Home does not open the dump again: the loaded heap stays.
    const analyses = () => commands.filter((command) => command === "run_desktop_analysis").length;
    await page.getByRole("link", { name: "Home", exact: true }).first().click();
    await page.getByRole("link", { name: "New workbench" }).click();
    await page.getByRole("link", { name: "Open or close" }).click();
    await page.getByRole("button", { name: "Open another" }).waitFor();
    await page.waitForTimeout(2_000);
    expect(analyses()).toBe(1);
    expect(new URL(page.url()).pathname).toBe("/");
    if (process.env.HOME_SCREENSHOT) {
      await page.screenshot({ path: resolve(process.env.HOME_SCREENSHOT), fullPage: true });
    }

    // A reload has lost the heap, so it opens the dump again.
    // The token outlives the router dropping it from the address.
    await page.goto(url.origin);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });
    expect(commands.filter((command) => command === "run_desktop_analysis")).toHaveLength(2);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("opening a large dump shows its progress and is cancelled from the UI", async () => {
  if (!BIG || !BIG_OBJECTS || !MNEMOSYNE_WEB) {
    throw new Error("set BIG, BIG_OBJECTS and MNEMOSYNE_WEB");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(BIG), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));

    // Every percentage of the reading stage the bar shows, recorded in the page:
    // that stage can be shorter than a few polls from here.
    await page.addInitScript(() => {
      const seen: number[] = [];
      Object.assign(window, { parsingSeen: seen });
      new MutationObserver(() => {
        const bar = document.querySelector('[role="progressbar"][aria-label="analyze operation progress"]');
        const now = bar?.getAttribute("aria-valuenow");
        if (now && bar?.parentElement?.innerText.startsWith("Parsing") && Number(now) !== seen.at(-1)) {
          seen.push(Number(now));
        }
      }).observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
    });
    await page.goto(url.href);
    const bar = page.getByRole("progressbar", { name: "analyze operation progress" });
    await page.waitForFunction(() => ((window as any).parsingSeen.at(-1) ?? 0) >= 20, undefined, { timeout: 30_000 });
    const parsing: number[] = await page.evaluate(() => (window as any).parsingSeen);
    expect(new Set(parsing).size).toBeGreaterThan(1);
    expect(parsing).toEqual([...parsing].sort((a, b) => a - b));
    if (PROGRESS_SCREENSHOT) {
      await page.screenshot({ path: resolve(PROGRESS_SCREENSHOT) });
    }

    const clicked = performance.now();
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByText(/^Cancelled · analyze/).waitFor({ timeout: 10_000 });
    const took = performance.now() - clicked;
    console.log(`cancelled after ${Math.round(took)} ms at ${parsing.at(-1)}% of reading`);
    expect(took).toBeLessThan(1_500);
    await page.getByText("Cancelled.", { exact: true }).waitFor();
    expect(await bar.count()).toBe(0);
    expect(await page.getByText("operation_cancelled").count()).toBe(0);
    expect(new URL(page.url()).pathname).toBe("/");
    if (CANCELLED_SCREENSHOT) {
      await page.screenshot({ path: resolve(CANCELLED_SCREENSHOT) });
    }

    // The next open starts again and finishes.
    await page.getByRole("button", { name: "Open heap dump" }).click();
    await openOldViews(page, 120_000);
    await page.getByText(BIG_OBJECTS).first().waitFor({ timeout: 30_000 });

    // A cancelled "Open another" says that the old heap is gone.
    await page.getByRole("button", { name: "Open another" }).click();
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("alert").getByText(`Cancelled. ${CLOSED}`).waitFor({ timeout: 30_000 });
    expect(new URL(page.url()).pathname).toBe("/");
    expect(await page.getByRole("button", { name: "Open another" }).count()).toBe(0);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 200_000);

test("a failed \"Open another\" says that no heap is open", async () => {
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB) {
    throw new Error("set DUMP, OBJECTS and MNEMOSYNE_WEB");
  }
  const target = resolve(import.meta.dir, "../../target");
  mkdirSync(target, { recursive: true });
  const directory = mkdtempSync(join(target, "browser-"));
  const dump = join(directory, "copy.hprof");
  copyFileSync(resolve(DUMP), dump);
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), dump, "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });

    writeFileSync(dump, "not a heap dump");
    await page.getByRole("button", { name: "Open another" }).click();
    await page.getByRole("alert").getByText(CLOSED).waitFor({ timeout: 30_000 });
    expect(new URL(page.url()).pathname).toBe("/");
    expect(await page.getByRole("button", { name: "Open another" }).count()).toBe(0);
    expect(await page.getByText("CURRENT HEAP").count()).toBe(0);
    if (process.env.FAILED_SCREENSHOT) {
      await page.screenshot({ path: resolve(process.env.FAILED_SCREENSHOT), fullPage: true });
    }

    // A good dump opens again.
    copyFileSync(resolve(DUMP), dump);
    await page.getByRole("button", { name: "Open heap dump" }).click();
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
    rmSync(directory, { recursive: true, force: true });
  }
}, 120_000);

test("a failed analyzer enrichment says that no heap is open", async () => {
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB) {
    throw new Error("set DUMP, OBJECTS and MNEMOSYNE_WEB");
  }
  const target = resolve(import.meta.dir, "../../target");
  mkdirSync(target, { recursive: true });
  const directory = mkdtempSync(join(target, "browser-"));
  const dump = join(directory, "copy.hprof");
  copyFileSync(resolve(DUMP), dump);
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), dump, "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });

    writeFileSync(dump, "not a heap dump");
    await page.getByRole("link", { name: "Artifact Explorer" }).first().click();
    await page.getByRole("checkbox", { name: /^Classloaders/ }).check();
    await page.getByRole("button", { name: "Run enrichment" }).click();
    await page.getByRole("alert").getByText(CLOSED).waitFor({ timeout: 30_000 });
    expect(new URL(page.url()).pathname).toBe("/");
    expect(await page.getByRole("button", { name: "Open another" }).count()).toBe(0);
    expect(await page.getByText("CURRENT HEAP").count()).toBe(0);
    if (process.env.ENRICH_SCREENSHOT) {
      await page.screenshot({ path: resolve(process.env.ENRICH_SCREENSHOT), fullPage: true });
    }

    // A good dump opens again.
    copyFileSync(resolve(DUMP), dump);
    await page.getByRole("button", { name: "Open heap dump" }).click();
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
    rmSync(directory, { recursive: true, force: true });
  }
}, 120_000);

test("the object inspector lists the first referrers of a much referenced object and counts them all", async () => {
  const { HUB, HUB_REFERRERS, HUB_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !HUB || !HUB_REFERRERS) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB, HUB and HUB_REFERRERS");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });

    // A reload would drop the open heap, so the router is moved in place.
    await page.evaluate((id) => {
      history.pushState({}, "", `/heap-explorer/object-inspector?objectId=${id}`);
      dispatchEvent(new PopStateEvent("popstate"));
    }, HUB);
    const section = page.locator("section", { has: page.getByRole("heading", { name: "Referrers (incoming)" }) }).last();
    await section.getByText(`Showing first 100 of ${HUB_REFERRERS}`, { exact: true }).waitFor({ timeout: 60_000 });
    expect(await section.getByRole("listitem").count()).toBe(100);
    if (HUB_SCREENSHOT) {
      await section.screenshot({ path: resolve(HUB_SCREENSHOT) });
    }
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the query console shows the first 1000 rows of a large result and counts them all", async () => {
  const { QUERY_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB) {
    throw new Error("set DUMP, OBJECTS and MNEMOSYNE_WEB");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });

    // A reload would drop the open heap, so the router is moved in place.
    await page.evaluate(() => {
      history.pushState({}, "", "/heap-explorer/query-console");
      dispatchEvent(new PopStateEvent("popstate"));
    });
    await page.getByLabel("Heap query").fill('SELECT @objectId, @className FROM "*"');
    await page.getByRole("button", { name: "Run Query" }).click();
    const note = page.getByText(/^showing 1000 of \d+ rows\.$/);
    await note.waitFor({ timeout: 60_000 });
    expect(await page.locator("table tbody tr").count()).toBe(1000);
    if (QUERY_SCREENSHOT) {
      await note.scrollIntoViewIfNeeded();
      await page.screenshot({ path: resolve(QUERY_SCREENSHOT) });
    }
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

/** Run a query of the whole heap from the palette. */
/** The workbench opens on the overview; the histogram is a link on it. */
async function openHistogram(page: Page) {
  await page.getByRole("button", { name: "Open histogram" }).click({ timeout: 60_000 });
}

async function runQuery(page: Page, query: string) {
  await page.getByRole("button", { name: "Run a query" }).click();
  await page.getByRole("combobox").fill(query);
  await page.keyboard.press("Enter");
}

/** The rows of `run`; `named` keeps the object names, the last column. */
function cliRows(args: string[], named = false): string[] {
  const out = Bun.spawnSync([resolve(process.env.MNEMOSYNE_CLI!), "run", resolve(DUMP!), ...args]);
  expect(out.exitCode).toBe(0);
  const text = out.stdout.toString();
  const columns = /^Columns: (.*)$/m.exec(text)?.[1]?.split(", ") ?? [];
  const rows = text.split("\n").filter((line) => line.includes(" | "));
  if (named || columns.at(-1) !== "object_name") return rows;
  return rows.map((line) => line.split(" | ").slice(0, columns.length - 1).join(" | "));
}

type QueryPage = {
  resultId: string;
  columns: { type: string }[];
  totalRows: number;
  rows: { id: number; cells: unknown[]; hasChildren: boolean }[];
};

/** A histogram from the host has a retained column `run` has not, empty until asked for. */
function written(page: QueryPage): string[] {
  return page.rows.map((row) =>
    row.cells
      .filter((cell) => cell !== null)
      .map((cell, at) => {
        if (page.columns[at].type !== "share") return String(cell);
        const [part, whole] = cell as [number, number];
        return `${((part * 100) / Math.max(whole, 1)).toFixed(2)}%`;
      })
      .join(" | "),
  );
}

test("registry queries run through the local server with the rows of the CLI", async () => {
  const { MNEMOSYNE_CLI, RUN_QUERY_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const token = url.searchParams.get("token")!;
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    await page.goto(url.href);
    await openOldViews(page);
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });

    // No screen calls these yet, so the page does, as its transport would.
    let operations = 0;
    const invoke = async (command: string, args: unknown) => {
      const text = await page.evaluate(
        async ([command, token, body]) =>
          (
            await fetch(`/invoke/${command}`, {
              method: "POST",
              headers: { "X-Mnemosyne-Token": token },
              body,
            })
          ).text(),
        [command, token, JSON.stringify(args)],
      );
      const lines = text.trim().split("\n").map((line) => JSON.parse(line));
      const last = lines[lines.length - 1];
      if ("error" in last) throw new Error(last.error);
      return { ok: last.ok, progress: lines.slice(0, -1).map((line) => line.progress) };
    };
    const operation = async (command: string, input: object) => {
      const context = { workspaceId: "browser", revision: 1, operationId: `op-${++operations}` };
      const { ok, progress } = await invoke(command, { input: { ...input, context } });
      expect(progress.at(-1).phase).toBe("complete");
      return ok.data as QueryPage;
    };

    const names = ((await invoke("list_queries", {})).ok as { name: string }[]).map((q) => q.name);
    expect(names).toContain("histogram");
    expect(names).toContain("dominator_tree");

    const histogram = await operation("run_query", { command: ["histogram"], limit: 20 });
    expect(written(histogram)).toEqual(cliRows(["--limit", "20", "histogram"]));
    const second = await operation("get_query_rows", { resultId: histogram.resultId, offset: 20, limit: 20 });
    expect(written(second)).toEqual(cliRows(["--offset", "20", "--limit", "20", "histogram"]));
    const arranged = await operation("get_query_rows", {
      resultId: histogram.resultId,
      sort: "class:asc",
      filters: ["class=java", "objects=>1"],
      limit: 30,
    });
    const options = ["--sort", "class:asc", "--filter", "class=java", "--filter", "objects=>1", "--limit", "30"];
    expect(arranged.rows.length).toBeGreaterThan(0);
    expect(written(arranged)).toEqual(cliRows([...options, "histogram"]));

    const tree = await operation("run_query", { command: ["dominator_tree"], limit: 20 });
    expect(written(tree)).toEqual(cliRows(["--limit", "20", "dominator_tree"]));
    // Row N of `run` has the id N - 1 where nothing sorted or filtered it.
    const parent = tree.rows.findIndex((row) => row.hasChildren);
    expect(parent).toBeGreaterThanOrEqual(0);
    const level = await operation("get_query_rows", { resultId: tree.resultId, path: [tree.rows[parent]!.id], limit: 20 });
    expect(written(level)).toEqual(cliRows(["--expand", String(parent + 1), "--limit", "20", "dominator_tree"]));

    const listed = await operation("run_query", {
      command: ["list_objects"],
      from: { resultId: histogram.resultId, rows: [[1]] },
      limit: 20,
    });
    expect(written(listed)).toEqual(cliRows(["--row", "2", "--limit", "20", "histogram"]));

    await invoke("close_query_result", { resultId: histogram.resultId });
    await expect(operation("get_query_rows", { resultId: histogram.resultId })).rejects.toThrow("No query result");
    if (RUN_QUERY_SCREENSHOT) {
      await page.screenshot({ path: resolve(RUN_QUERY_SCREENSHOT) });
    }
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the workbench opens a heap in tabs with a side inspector and a status bar", async () => {
  const { MNEMOSYNE_CLI, WORKBENCH_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const commands = watchCommands(page);
    const sent = (command: string) => commands().filter((name) => name === command).length;

    await page.goto(url.href);
    await inWorkbench(page);
    await openHistogram(page);

    // The top bar and the first histogram row.
    const banner = page.getByRole("banner");
    await banner.getByText(`${OBJECTS} objects · 863 classes`).waitFor({ timeout: 30_000 });
    const rows = page.locator("tbody tr");
    const [name, objects] = cliRows(["--limit", "1", "histogram"])[0]!.split(" | ");
    const top = await rows.first().innerText();
    expect(top).toContain(name!);
    expect(top).toContain(Number(objects).toLocaleString("en-US"));
    expect((await rows.first().boundingBox())!.y).toBeLessThanOrEqual(150);
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor();

    // Two queries give two tabs.
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    await runQuery(page, "dominator_tree");
    const address = cliRows(["--limit", "1", "dominator_tree"])[0]!.split(" | ")[0]!;
    await rows.first().getByText(address).waitFor();
    if (WORKBENCH_SCREENSHOT) {
      await page.screenshot({ path: resolve(WORKBENCH_SCREENSHOT.replace(/\.png$/, "-tree.png")) });
    }
    expect(await tabs.allInnerTexts()).toEqual(["Overview", "Histogram", "Dominator tree"]);

    // A finished result is shown again, not computed again.
    // Two queries for the overview, one for each tab, and the palette's classes, once.
    expect(sent("run_query")).toBe(5);
    await runQuery(page, "histogram");
    await rows.first().getByText(name!).waitFor();
    expect(await tabs.count()).toBe(3);
    expect(sent("run_query")).toBe(5);

    // Selecting rows fills the status bar and the inspector.
    await rows.nth(0).click();
    await rows.nth(1).click({ modifiers: ["Control"] });
    await status.getByText(/^2 selected · [\d,]+ objects · .+ shallow$/).waitFor();
    const inspector = page.getByRole("complementary", { name: "Inspector" });
    await inspector.getByText("last selected of 2").waitFor();
    if (WORKBENCH_SCREENSHOT) {
      await page.screenshot({ path: resolve(WORKBENCH_SCREENSHOT) });
      await page.emulateMedia({ colorScheme: "light" });
      await page.screenshot({ path: resolve(WORKBENCH_SCREENSHOT.replace(/\.png$/, "-light.png")) });
      await page.emulateMedia({ colorScheme: "dark" });
    }

    // The inspector is resized by keyboard, and starts collapsed when narrow.
    const width = async () => (await inspector.boundingBox())!.width;
    expect(await width()).toBe(340);
    await page.getByRole("separator", { name: "Resize inspector" }).press("ArrowLeft");
    expect(await width()).toBe(360);
    await page.setViewportSize({ width: 1200, height: 900 });
    await inspector.waitFor({ state: "hidden" });
    await page.getByRole("button", { name: "Inspector" }).click();
    await inspector.waitFor();
    await page.setViewportSize({ width: 1440, height: 900 });

    // Ctrl W closes the tab and its result; Overview stays.
    await page.keyboard.press("Control+w");
    expect(await tabs.allInnerTexts()).toEqual(["Overview", "Dominator tree"]);
    await page.keyboard.press("Control+w");
    await page.keyboard.press("Control+w");
    expect(await tabs.allInnerTexts()).toEqual(["Overview"]);
    // Both results are kept, to be opened again from the history. The one closed
    // is the row of facts, which the page has read.
    expect(sent("close_query_result")).toBe(1);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the workbench table scrolls, sorts, filters, sums, resizes and opens tree rows", async () => {
  const { MNEMOSYNE_CLI, MAT_DUMP, TABLE_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI || !MAT_DUMP) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB, MNEMOSYNE_CLI and MAT_DUMP");
  }
  const browser = await chromium.launch({ channel: "chrome" });
  const errors: string[] = [];

  async function onDump(dump: string, work: (page: Page) => Promise<void>) {
    const server = Bun.spawn([resolve(MNEMOSYNE_WEB!), resolve(dump), "--ui", resolve(import.meta.dir, "../dist")], {
      stdout: "pipe",
      stderr: "inherit",
    });
    try {
      const first = await server.stdout.getReader().read();
      const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
      page.on("pageerror", (error) => errors.push(error.message));
      await page.goto(new TextDecoder().decode(first.value).trim());
      await inWorkbench(page);
    await openHistogram(page);
      await page.locator("tbody tr[aria-selected]").first().waitFor({ timeout: 60_000 });
      await work(page);
      await page.close();
    } finally {
      server.kill();
      await server.exited;
    }
  }
  const shot = async (page: Page, name: string) => {
    if (TABLE_SCREENSHOT) await page.screenshot({ path: resolve(TABLE_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
  };
  const data = (page: Page) => page.locator("tbody tr[aria-selected]");
  /** The class, objects and shallow cells of the rows in the page. */
  const texts = (page: Page) =>
    data(page).evaluateAll((rows) =>
      rows.map((row) =>
        [...row.querySelectorAll("td")].map((cell) => (cell.querySelector("[title]")?.getAttribute("title") ?? cell.textContent)!),
      ),
    );
  const rowElements = (page: Page) => page.locator("tbody tr").count();
  const toEnd = (page: Page) => page.locator(".wb-scroll").evaluate((box) => (box.scrollTop = box.scrollHeight));
  const filter = async (page: Page, column: string, criteria: string) => {
    const box = page.getByRole("textbox", { name: `Filter ${column}` });
    await box.fill(criteria);
    await box.press("Enter");
  };

  try {
    await onDump(DUMP, async (page) => {
      const status = page.getByRole("contentinfo");
      await status.getByText("863 of 863 rows").waitFor();
      expect(await rowElements(page)).toBeLessThan(100);
      await page.getByText("Total of 863 rows").waitFor();
      expect(await page.locator("tfoot").innerText()).toContain(OBJECTS);

      // The last row, which was in no page fetched at first.
      const all = cliRows(["histogram"]);
      await toEnd(page);
      const last = all[all.length - 1]!.split(" | ")[0]!;
      await data(page).last().getByTitle(last, { exact: true }).waitFor();
      expect(await rowElements(page)).toBeLessThan(100);

      // P1-09 acceptance: MAT's eight rows.
      await filter(page, "Objects", ">1000");
      await status.getByText("8 of 863 rows").waitFor();
      const classes = page.locator("thead").getByRole("button", { name: "Class" });
      await classes.click();
      await page.locator('th[data-column="class"][aria-sort="ascending"]').waitFor();
      expect((await texts(page)).map((row) => [row[0], row[1]])).toEqual([
        ["byte[]", "10,325"],
        ["DumpSet$Node", "20,000"],
        ["DumpSet$Value", "1,802"],
        ["java.lang.Integer", "1,306"],
        ["java.lang.Object[]", "1,061"],
        ["java.lang.String", "8,238"],
        ["java.util.concurrent.ConcurrentHashMap$Node", "2,107"],
        ["java.util.HashMap$Node", "1,556"],
      ]);
      await page.getByText("Total of 8 filtered rows").waitFor();
      expect(await page.locator("tfoot").innerText()).toContain("46,395");

      // Selection stays with its row when sorted and filtered anew.
      await data(page).nth(5).click();
      await classes.click();
      await page.locator('th[data-column="class"][aria-sort="descending"]').waitFor();
      expect(await page.locator('tr[aria-selected="true"]').innerText()).toContain("String");
      expect((await texts(page))[2]![0]).toBe("java.lang.String");
      await shot(page, "-filtered");

      // A bad filter is said at its box and changes nothing.
      await filter(page, "Shallow", "much");
      await page.getByRole("alert").getByText("'much' is not a number filter").waitFor();
      expect(await data(page).count()).toBe(8);
      await shot(page, "-bad-filter");
      await filter(page, "Shallow", "");
      await filter(page, "Objects", "");
      await status.getByText("863 of 863 rows").waitFor();
      expect(await page.getByRole("alert").count()).toBe(0);

      await filter(page, "Class", "java\\.util\\..*");
      await page.getByText(/^Total of \d+ filtered rows$/).waitFor();
      await page.getByRole("button", { name: "Shallow" }).click();
      await page.locator('th[data-column="shallow_size"][aria-sort="descending"]').waitFor();
      await filter(page, "Class", "nothing has this name");
      await page.getByText("No rows match the filter.").waitFor();
      await filter(page, "Class", "java\\.util\\..*");
      await data(page).first().waitFor();
      const first = (await texts(page))[0]!;
      expect(first.slice(0, 2)).toEqual(["java.util.concurrent.ConcurrentHashMap$Node[]", "37"]);
      expect(first[2]).toBe("89.6 KB");
      await filter(page, "Class", "");
      await status.getByText("863 of 863 rows").waitFor();

      // Widths by keyboard and by drag, kept when the tab is left.
      const header = page.locator('th[data-column="objects"]');
      const width = async () => Math.round((await header.boundingBox())!.width);
      const before = await width();
      const grip = page.getByRole("separator", { name: "Resize Objects" });
      await grip.press("ArrowRight");
      expect(await width()).toBeGreaterThan(before);
      const at = (await grip.boundingBox())!;
      const wider = await width();
      await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
      await page.mouse.down();
      await page.mouse.move(at.x + 80, at.y + at.height / 2);
      await page.mouse.up();
      const dragged = await width();
      expect(dragged).toBeGreaterThan(wider + 40);
      await page.getByRole("tab", { name: "Overview" }).click();
      await page.getByRole("tab", { name: "Histogram" }).click();
      expect(await width()).toBe(dragged);

      // Shift takes a range, also past the rows held.
      await data(page).first().click();
      await toEnd(page);
      await data(page).last().getByTitle(last, { exact: true }).waitFor();
      await data(page).last().click({ modifiers: ["Shift"] });
      await status.getByText(`863 selected · ${OBJECTS} objects`).waitFor();

      // A tree: 25 rows, rows under a row, then 50 more.
      await runQuery(page, "dominator_tree");
      await status.getByText(/^25 of [\d,]+ rows$/).waitFor({ timeout: 30_000 });
      const top = cliRows(["--limit", "25", "dominator_tree"]).map((row) => row.split(" | ")[0]!);
      // The address is part of the "Object" column.
      const objects = await data(page).locator("td:first-child").allTextContents();
      expect(objects.map((object) => /@ (0x[0-9A-F]+)/.exec(object)?.[1])).toEqual(top);
      await page.getByRole("button", { name: "Open row" }).first().click();
      const below = cliRows(["--expand", "1", "--limit", "3", "dominator_tree"]).map((row) => row.split(" | ")[0]!);
      await page.locator('tbody tr[aria-level="2"]').first().waitFor();
      const opened = await page.locator('tbody tr[aria-level="2"] td:first-child').allInnerTexts();
      for (const address of below) expect(opened.join()).toContain(address);
      await shot(page, "-tree");
      await page.getByRole("button", { name: "Close row" }).click();
      expect(await page.locator('tbody tr[aria-level="2"]').count()).toBe(0);
      await toEnd(page);
      await page.getByRole("button", { name: /^Show 50 more of / }).click();
      await status.getByText(/^75 of [\d,]+ rows$/).waitFor();
    });

    await onDump(MAT_DUMP, async (page) => {
      const out = Bun.spawnSync([resolve(MNEMOSYNE_CLI), "run", resolve(MAT_DUMP), "histogram"]);
      const rows = out.stdout.toString().split("\n").filter((line) => line.includes(" | "));
      const last = rows[rows.length - 1]!.split(" | ")[0]!;
      await toEnd(page);
      await data(page).last().getByTitle(last, { exact: true }).waitFor();
      expect(await rowElements(page)).toBeLessThan(100);
      await shot(page, "-end");
    });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
  }
}, 180_000);

test("the row menu runs the registry's queries on the selected rows", async () => {
  const { MNEMOSYNE_CLI, MENU_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await openHistogram(page);
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    const data = page.locator("tbody tr[aria-selected]");
    const row = (name: string) => data.filter({ has: page.getByTitle(name, { exact: true }) });
    const menu = page.getByRole("menu", { name: "Queries for the selected rows" });
    const item = (name: string) => menu.getByRole("menuitem", { name });
    const shot = async (name: string) => {
      if (MENU_SCREENSHOT) await page.screenshot({ path: resolve(MENU_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };

    // Every query that takes objects, and no other.
    const registry = await page.evaluate(() =>
      (window as never as { __MNEMOSYNE_QUERY_BRIDGE__: { listQueries: () => Promise<{ name: string; category: string; objects: string; flags: { name: string }[] }[]> } })
        .__MNEMOSYNE_QUERY_BRIDGE__.listQueries(),
    );
    // The menu keeps each category together, in the order the registry first names them.
    const categories = [...new Set(registry.map((query) => query.category))];
    const takers = [...registry]
      .sort((a, b) => categories.indexOf(a.category) - categories.indexOf(b.category))
      // The row stands for many objects, so a query of exactly one is not offered.
      .filter((query) => query.objects !== "none" && query.objects !== "one")
      // A query that follows references either way has an entry for each.
      .flatMap((query) => {
        const name = query.name.replace(/_/g, " ");
        const either = query.flags.some((flag) => flag.name === "inbound");
        if (either) return [`${name}: outgoing references`, `${name}: incoming references`];
        // It asks for its exclusions first.
        return [query.name === "customized_retained_set" ? `${name}…` : name];
      });
    await row("java.lang.String").click({ button: "right" });
    await menu.waitFor();
    expect((await menu.getByRole("menuitem").allInnerTexts()).map((text) => text.toLowerCase().replace(/\s*›$/, ""))).toEqual([...takers, "copy"]);
    await status.getByText(/^1 selected · 8,238 objects/).waitFor();
    await shot("");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    await page.emulateMedia({ colorScheme: "dark" });

    // Escape closes it, as does a click elsewhere.
    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "hidden" });
    await row("java.lang.String").click({ button: "right" });
    // Near its left end: a menu of every query covers the middle of the header.
    await page.getByRole("banner").click({ position: { x: 20, y: 20 } });
    await menu.waitFor({ state: "hidden" });

    // P2-03 acceptance: the String row's objects.
    await row("java.lang.String").click({ button: "right" });
    await item("List objects: outgoing references").click();
    await status.getByText("8,238 of 8,238 rows").waitFor({ timeout: 30_000 });
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    expect(await tabs.allInnerTexts()).toEqual(["Overview", "Histogram", "List objects String"]);
    await shot("-list");

    // An object under two rows is two selected rows and one object.
    await data.nth(0).click();
    await page.keyboard.press("ArrowRight");
    const classRows = data.filter({ hasText: "<class>" });
    await classRows.first().waitFor();
    await data.filter({ hasText: "java.lang.String" }).filter({ hasNotText: "<class>" }).nth(1).click();
    await page.keyboard.press("ArrowRight");
    await classRows.nth(1).waitFor();
    await classRows.nth(0).click();
    const one = await status.getByText(/^1 selected/).innerText();
    await classRows.nth(1).click({ modifiers: ["Control"] });
    await status.getByText(one.replace(/^1 selected/, "2 selected")).waitFor();

    // One submenu at a time.
    await data.first().click({ button: "right" });
    await item("Paths to GC roots").click();
    const paths = page.getByRole("menu", { name: "Paths to GC roots" });
    await paths.waitFor();
    await item("Copy").click();
    await page.getByRole("menu", { name: "Copy" }).waitFor();
    expect(await paths.count()).toBe(0);
    await shot("-submenu");
    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "hidden" });

    // The rows of a result have the menu too: one object, by its own histogram.
    await data.first().click({ button: "right" });
    await item("Histogram").click();
    await status.getByText("1 of 1 rows").waitFor();
    await row("java.lang.String").waitFor();

    // By keyboard: two selected rows stand for the objects of both.
    await tabs.filter({ hasText: /^Histogram$/ }).click();
    await data.first().waitFor();
    await row("java.lang.String").click();
    await row("java.lang.Integer").click({ modifiers: ["Control"] });
    await page.keyboard.press("Shift+F10");
    await menu.waitFor();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await status.getByText("9,544 of 9,544 rows").waitFor({ timeout: 30_000 });
    expect(await tabs.last().innerText()).toBe("List objects 2 rows");

    // A tree row gives its object.
    await runQuery(page, "dominator_tree");
    await status.getByText(/^25 of [\d,]+ rows$/).waitFor();
    await data.first().click({ button: "right" });
    await item("Show retained set").click();
    const retained = cliRows(["--limit", "1", "dominator_tree"])[0]!.split(" | ")[0]!;
    const expected = cliRows(["show_retained_set", retained]);
    await status.getByText(`${expected.length.toLocaleString("en-US")} of ${expected.length.toLocaleString("en-US")} rows`).waitFor({ timeout: 30_000 });
    await shot("-retained");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the workbench keeps a history and goes back and forward through its tabs", async () => {
  const { MNEMOSYNE_CLI, HISTORY_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const commands = watchCommands(page);
    const sent = (command: string) => commands().filter((name) => name === command).length;

    await page.goto(url.href);
    await inWorkbench(page);
    await openHistogram(page);
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    const data = page.locator("tbody tr[aria-selected]");
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    const active = page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true });
    const back = page.getByRole("button", { name: "Back" });
    const forward = page.getByRole("button", { name: "Forward" });
    const history = page.getByRole("menu", { name: "History" });
    const openHistory = () => page.getByRole("button", { name: "History" }).click();

    // A run on a row, then one of the whole heap.
    await data.filter({ has: page.getByTitle("java.lang.String", { exact: true }) }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "List objects: outgoing references" }).click();
    await status.getByText("8,238 of 8,238 rows").waitFor({ timeout: 30_000 });
    const object = await data.first().innerText();
    await runQuery(page, "dominator_tree");
    await status.getByText(/^25 of [\d,]+ rows$/).waitFor();
    expect(sent("run_query")).toBe(6);

    // Back and forward, by button and by key.
    expect(await forward.isDisabled()).toBe(true);
    await back.click();
    expect(await active.innerText()).toBe("List objects String");
    await page.keyboard.press("Alt+ArrowLeft");
    expect(await active.innerText()).toBe("Histogram");
    await forward.click();
    expect(await active.innerText()).toBe("List objects String");
    await page.keyboard.press("Alt+ArrowRight");
    expect(await active.innerText()).toBe("Dominator tree");
    expect(page.url()).toContain("/workbench");

    // A closed tab is listed, and opens again without a new run.
    await page.getByRole("button", { name: "Close List objects String" }).click();
    expect(await tabs.allInnerTexts()).toEqual(["Overview", "Histogram", "Dominator tree"]);
    await openHistory();
    const items = history.getByRole("menuitem");
    expect((await items.allInnerTexts()).map((text) => text.replace(/\s+/g, " "))).toEqual([
      "Dominator tree",
      "List objects String closed",
      "Histogram",
    ]);
    if (HISTORY_SCREENSHOT) await page.screenshot({ path: resolve(HISTORY_SCREENSHOT) });
    await openHistory();
    await history.waitFor({ state: "hidden" });
    // Back passes over the closed tab.
    await back.click();
    expect(await active.innerText()).toBe("Histogram");
    await openHistory();
    await items.filter({ hasText: "List objects String" }).click();
    await status.getByText("8,238 of 8,238 rows").waitFor();
    expect(await data.first().innerText()).toBe(object);
    expect(await active.innerText()).toBe("List objects String");
    expect(sent("run_query")).toBe(6);

    // So does the query menu, and the history by keyboard.
    await page.keyboard.press("Control+w");
    await page.getByRole("button", { name: "History" }).press("Enter");
    await history.waitFor();
    await page.keyboard.press("Enter");
    await status.getByText("8,238 of 8,238 rows").waitFor();
    expect(sent("run_query")).toBe(6);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the palette and the argument dialog run any query of the registry", async () => {
  const { MNEMOSYNE_CLI, PALETTE_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    const palette = page.getByRole("dialog", { name: "Command palette" });
    const search = page.getByRole("combobox");
    const option = (name: string | RegExp) => palette.getByRole("option", { name });
    const shot = async (name: string) => {
      if (PALETTE_SCREENSHOT) await page.screenshot({ path: resolve(PALETTE_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };

    // A class is found before any histogram was opened, and the ones not listed are counted.
    // Every class of the histogram, those without objects too.
    const maps = cliRows(["histogram"]).filter((line) => /hashmap/i.test(line.split(" | ")[0]!)).length;
    expect(maps).toBeGreaterThan(5);
    await page.keyboard.press("Control+k");
    await search.fill("hashmap");
    await palette.getByText("Classes", { exact: true }).waitFor();
    await option(/^java\.util\.HashMap\b.*objects/).first().waitFor();
    await palette.getByText(`5 of ${maps} classes`, { exact: false }).waitFor();
    await shot("-fresh");
    await search.fill("no.such.Class");
    await palette.getByText("Nothing matches.").waitFor();
    await page.keyboard.press("Escape");
    await palette.waitFor({ state: "hidden" });

    await openHistogram(page);
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    const data = page.locator("tbody tr[aria-selected]");
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");

    // Every query of the registry is listed, with nothing selected.
    const registry = await page.evaluate(() =>
      (window as never as { __MNEMOSYNE_QUERY_BRIDGE__: { listQueries: () => Promise<{ name: string }[]> } })
        .__MNEMOSYNE_QUERY_BRIDGE__.listQueries(),
    );
    await page.keyboard.press("Control+k");
    await palette.waitFor();
    const listed = (await palette.getByRole("option").allInnerTexts()).map((text) => text.toLowerCase());
    for (const query of registry) {
      // One query is listed by another name than its command's.
      const label = query.name === "path2gc" ? "paths to gc roots" : query.name.replace(/_/g, " ");
      expect(listed.some((line) => line.startsWith(label))).toBe(true);
    }
    await shot("");
    await page.keyboard.press("Escape");
    await palette.waitFor({ state: "hidden" });

    // P2-05 acceptance: dominator_tree by name, all by keyboard.
    await page.keyboard.press("Control+k");
    await search.fill("dominator_tree");
    await page.keyboard.press("Enter");
    await status.getByText(/^25 of [\d,]+ rows$/).waitFor();
    expect(await data.first().innerText()).toContain("class DumpSet");
    expect(await data.first().innerText()).toContain("3.5");
    expect(await tabs.last().innerText()).toBe("Dominator tree");

    // A required argument left empty: the query's message, and no tab.
    await page.keyboard.press("Control+k");
    await search.fill("list obj");
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "List objects" });
    await dialog.waitFor();
    await dialog.getByRole("button", { name: "Run" }).click();
    await dialog.getByRole("alert").getByText("needs objects").waitFor();
    expect(await tabs.allInnerTexts()).toEqual(["Overview", "Histogram", "Dominator tree"]);
    await shot("-arguments");

    // So is a wrong one; then a right one runs, with its switch.
    const objects = dialog.getByRole("textbox", { name: /Objects/ });
    await objects.fill("0x1");
    await page.keyboard.press("Control+Enter");
    await dialog.getByRole("alert").getByText("no object at 0x1").waitFor();
    await objects.fill("java.lang.Number");
    await dialog.getByRole("checkbox", { name: /Include subclasses/ }).check();
    await page.keyboard.press("Control+Enter");
    const numbers = cliRows(["list_objects", "java.lang.Number", "-include_subclasses"]).length.toLocaleString("en-US");
    await status.getByText(`${numbers} of ${numbers} rows`).waitFor({ timeout: 30_000 });
    expect(await tabs.last().innerText()).toBe("List objects Number -include_subclasses");

    // A typed command line.
    await page.keyboard.press("Control+k");
    await search.fill("histogram java.lang.String");
    await page.keyboard.press("Enter");
    await status.getByText("1 of 1 rows").waitFor();
    await data.filter({ has: page.getByTitle("java.lang.String", { exact: true }) }).waitFor();

    // A class found by name, then queries on the selected rows.
    await tabs.filter({ hasText: /^Histogram$/ }).click();
    await data.filter({ has: page.getByTitle("java.lang.String", { exact: true }) }).click();
    await page.keyboard.press("Control+k");
    await palette.getByText("Run on 1 selected row").waitFor();
    await search.fill("string");
    await palette.getByText("Classes", { exact: true }).waitFor();
    await option(/^java\.lang\.String\b.*8,238 objects/).waitFor();
    await shot("-classes");
    await search.fill("list");
    await shot("-selected");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    // Shift Enter asks for the arguments, with the selection filled in.
    await page.keyboard.press("Shift+Enter");
    await dialog.getByText("8,238 objects, from your selection").waitFor();
    await shot("-arguments-selected");
    await page.keyboard.press("Control+Enter");
    await status.getByText("8,238 of 8,238 rows").waitFor({ timeout: 30_000 });
    expect(await tabs.last().innerText()).toBe("List objects String");

    // What was run is recent, and is shown again.
    await page.keyboard.press("Control+k");
    await option(/^Dominator tree/).first().click();
    expect(await page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true }).innerText()).toBe("Dominator tree");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the workbench is used from the keyboard, copies rows and opens an address", async () => {
  const { MNEMOSYNE_CLI, KEYBOARD_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const context = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      colorScheme: "dark",
      permissions: ["clipboard-read", "clipboard-write"],
    });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    // The links can be pressed once the overview has loaded.
    await page.getByRole("table", { name: "Biggest objects by retained size" }).waitFor({ timeout: 60_000 });
    await page.getByRole("button", { name: "Open histogram" }).press("Enter");
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    const selected = page.locator('tbody tr[aria-selected="true"]');
    const table = page.getByRole("group", { name: "Result rows" });
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    const current = page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true });
    const palette = page.getByRole("dialog", { name: "Command palette" });
    const search = page.getByRole("combobox");
    const press = (key: string) => page.keyboard.press(key);
    const focused = (locator: typeof table) => locator.evaluate((element) => element === document.activeElement);
    const names = async () => (await selected.allInnerTexts()).map((text) => text.split("\t")[0]!.trim());
    const shot = async (name: string) => {
      if (KEYBOARD_SCREENSHOT) await page.screenshot({ path: resolve(KEYBOARD_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };

    // The table has the keys. Arrows move, Shift extends.
    await table.and(page.locator(":focus")).waitFor();
    const classes = cliRows(["--limit", "3", "histogram"]).map((row) => row.split(" | ")[0]!);
    await press("ArrowDown");
    await selected.first().waitFor();
    await press("ArrowDown");
    await page.waitForFunction(() => document.querySelectorAll('tbody tr[aria-selected="true"]').length === 1);
    await press("Shift+ArrowDown");
    await page.waitForFunction(() => document.querySelectorAll('tbody tr[aria-selected="true"]').length === 2);

    // Ctrl C copies them with the header.
    await press("Control+c");
    const copied = (await page.evaluate(() => navigator.clipboard.readText())).split("\n");
    expect(copied.length).toBe(3);
    expect(copied[0]!.split("\t").length).toBeGreaterThan(2);
    expect(copied[0]!.startsWith("Class")).toBe(true);
    expect(copied.slice(1).map((line) => line.split("\t")[0])).toEqual(classes.slice(1, 3));
    await shot("");

    // Ctrl moves a cursor without selecting; Space adds its row or takes it out.
    const eight = cliRows(["--limit", "8", "histogram"]).map((row) => row.split(" | ")[0]!);
    const picks = async (keys: string[], lines: number[], cursor: number) => {
      for (const key of keys) await press(key);
      const wanted = JSON.stringify({ lines, cursor });
      // The table is at its top, so a row's place among the rows is its line.
      await page.waitForFunction((wanted) => {
        const rows = [...document.querySelectorAll("tbody tr:not(.wb-space)")];
        const now = {
          lines: rows.flatMap((row, at) => (row.getAttribute("aria-selected") === "true" ? [at] : [])),
          cursor: rows.findIndex((row) => row.hasAttribute("data-cursor")),
        };
        return JSON.stringify(now) === wanted;
      }, wanted, { timeout: 5_000 });
    };
    await picks(["Control+ArrowDown", "Control+ArrowDown"], [1, 2], 4);
    await picks(["Space"], [1, 2, 4], 4);
    await picks(["Control+ArrowDown", "Control+Space"], [1, 2, 4, 5], 5);
    await picks(["Control+Space"], [1, 2, 4], 5);
    // Shift Space adds the rows from the last selected one, as Shift click does.
    await picks(["Control+ArrowDown", "Control+ArrowDown", "Shift+Space"], [1, 2, 4, 5, 6, 7], 7);
    await shot("-cursor");
    await press("Control+c");
    const apart = (await page.evaluate(() => navigator.clipboard.readText())).split("\n").slice(1);
    expect(apart.map((line) => line.split("\t")[0])).toEqual([1, 2, 4, 5, 6, 7].map((at) => eight[at]!));
    expect(await table.evaluate((element) => element.scrollTop)).toBe(0);
    // A plain arrow goes on from the cursor, not from the last selected row.
    await picks(Array(5).fill("Control+ArrowUp"), [1, 2, 4, 5, 6, 7], 2);
    await picks(["ArrowUp"], [1], 1);

    // The row menu takes the keys and gives them back.
    await press("Shift+F10");
    await page.getByRole("menu").first().waitFor();
    await press("Escape");
    await page.getByRole("menu").first().waitFor({ state: "hidden" });
    expect(await focused(table)).toBe(true);

    // Enter lists the row's objects; Alt Left goes back; the keys follow.
    await press("ArrowUp");
    await page.waitForFunction(() => document.querySelectorAll('tbody tr[aria-selected="true"]').length === 1);
    await press("Enter");
    await status.getByText(/^[\d,]+ of [\d,]+ rows$/).waitFor({ timeout: 30_000 });
    await current.getByText(/^List objects /).waitFor();
    await table.and(page.locator(":focus")).waitFor();
    await press("Alt+ArrowLeft");
    await status.getByText("863 of 863 rows").waitFor();
    expect(await current.innerText()).toBe("Histogram");
    await table.and(page.locator(":focus")).waitFor();
    expect(await selected.count()).toBe(1);

    // R is registered.
    await press("r");
    await current.getByText(/^Show retained set/).waitFor({ timeout: 30_000 });
    // Close it and the list before it, back to the histogram.
    await press("Alt+w");
    await current.getByText(/^List objects /).waitFor();
    await press("Alt+w");
    await status.getByText("863 of 863 rows").waitFor();
    await table.and(page.locator(":focus")).waitFor();

    // Ctrl F is the filter.
    await press("Control+f");
    expect(await page.evaluate(() => document.activeElement?.closest(".wb-class-filter") !== null)).toBe(true);
    await page.keyboard.type("DumpSet\\$Node");
    await press("Enter");
    await status.getByText("1 of 863 rows").waitFor();

    // A tree: Right and Left open and close.
    await press("Control+k");
    await search.fill("dominator_tree");
    await press("Enter");
    await status.getByText(/^25 of [\d,]+ rows$/).waitFor();
    await table.and(page.locator(":focus")).waitFor();
    const all = page.locator("tbody tr[aria-selected]");
    await press("ArrowDown");
    await selected.first().waitFor();
    const root = await names();
    await press("ArrowRight");
    await page.waitForFunction(() => document.querySelectorAll('tbody tr[aria-level="2"]').length > 0);
    await press("ArrowRight");
    await page.waitForFunction(() => document.querySelector('tbody tr[aria-selected="true"]')?.getAttribute("aria-level") === "2");
    await press("ArrowLeft");
    await page.waitForFunction(() => document.querySelector('tbody tr[aria-selected="true"]')?.getAttribute("aria-level") === "1");
    expect((await names()).map((text) => text.replace(/[▸▾\s]/g, ""))).toEqual(root.map((text) => text.replace(/[▸▾\s]/g, "")));
    await press("ArrowLeft");
    await page.waitForFunction(() => document.querySelectorAll('tbody tr[aria-level="2"]').length === 0);
    expect(await all.count()).toBeGreaterThan(1);

    // An address from a log: the class object opens its class.
    await press("Control+k");
    await search.fill("0xF0800000");
    await shot("-address");
    await press("Enter");
    await status.getByText("1 of 1 rows").waitFor();
    const row = await all.first().innerText();
    expect(row).toContain("class DumpSet");
    expect(cliRows(["list_objects", "0xf0800000"])[0]).toContain("3673656");
    expect(row).toContain("3.5");

    // One that no object has, and one that is not an address: no tab.
    const before = await tabs.allInnerTexts();
    await press("Control+k");
    await search.fill("0x1");
    await press("Enter");
    await palette.getByRole("alert").getByText("no object at 0x1").waitFor();
    expect(await tabs.allInnerTexts()).toEqual(before);
    await shot("-no-object");
    await search.fill("0xzz");
    await palette.getByRole("alert").getByText("Not an address").waitFor();
    await press("Enter");
    expect(await tabs.allInnerTexts()).toEqual(before);
    await press("Escape");
    await palette.waitFor({ state: "hidden" });
    await table.and(page.locator(":focus")).waitFor();

    // Escape with nothing open stops the running query.
    await page.route("**/run_query*", async (route) => {
      await new Promise((done) => setTimeout(done, 1500));
      await route.continue();
    });
    const cancel = page.waitForRequest((request) => request.url().includes("cancel"));
    await press("Control+k");
    await search.fill("histogram java.lang.String");
    await press("Enter");
    await status.getByText(/^Running /).waitFor();
    await press("Escape");
    await cancel;
    await page.unrouteAll({ behavior: "ignoreErrors" });
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the workbench opens on the overview, whose biggest objects are rows with a menu", async () => {
  const { MNEMOSYNE_CLI, OVERVIEW_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);

    const active = page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true });
    const bars = page.getByRole("table", { name: "Biggest objects by retained size" });
    await bars.waitFor({ timeout: 60_000 });
    expect(await active.innerText()).toBe("Overview");

    // The facts of docs/parity/specs/P2-07-overview.md, as MAT gives them.
    const facts = page.getByRole("region", { name: "Heap facts" });
    const fact = (label: string) => facts.locator("dl > div", { has: page.locator("dt", { hasText: new RegExp(`^${label}$`) }) }).locator("dd").innerText();
    expect(await fact("Used heap")).toBe("5.4 MB");
    expect(await fact("Objects")).toBe(OBJECTS);
    expect(await fact("Classes")).toBe("863");
    expect(await fact("Class loaders")).toBe("5");
    expect(await fact("GC roots")).toBe("832");
    expect(await fact("JVM")).toBe("21.0.13.1");
    expect(await fact("Identifier size")).toBe("64-bit");
    expect(await fact("Compressed references")).toBe("yes");
    // The host gives the page the file name only, never the path.
    expect(await fact("File")).toBe(resolve(DUMP).split("/").pop()!);
    expect(await fact("File size")).toBe("8,787,177 bytes");
    expect(await fact("Taken")).toMatch(/^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d UTC$/);

    // Three objects as the CLI lists them, and everything else.
    const rows = bars.locator("tr");
    const told = cliRows(["biggest_objects"]).map((line) => line.split(" | "));
    expect(await rows.count()).toBe(told.length);
    expect(told.length).toBe(4);
    const texts = await rows.allInnerTexts();
    expect(texts[0]).toContain("DumpSet");
    expect(texts[0]).toContain("3.5 MB · 65.0%");
    expect(texts[1]).toContain("831.3 KB");
    expect(texts[2]).toContain("105.1 KB");
    expect(texts[3]).toContain("Everything else");
    expect(texts[3]).toContain("997.2 KB");
    if (OVERVIEW_SCREENSHOT) await page.screenshot({ path: resolve(OVERVIEW_SCREENSHOT) });

    // A bar is a row: it is selected, inspected and has the menu.
    const status = page.getByRole("contentinfo");
    await rows.nth(0).click();
    await status.getByText(/^1 selected · 1 objects · 8 B shallow$/).waitFor();
    const inspector = page.getByRole("complementary", { name: "Inspector" });
    await inspector.getByText(told[0]![0]!).waitFor();
    await rows.nth(3).click();
    expect(await rows.nth(3).getAttribute("aria-selected")).toBeNull();
    await rows.nth(1).click({ button: "right" });
    const menu = page.getByRole("menu", { name: "Queries for the selected rows" });
    await menu.waitFor();
    if (OVERVIEW_SCREENSHOT) {
      await page.screenshot({ path: resolve(OVERVIEW_SCREENSHOT.replace(/\.png$/, "-menu.png")) });
      await page.emulateMedia({ colorScheme: "light" });
      await page.screenshot({ path: resolve(OVERVIEW_SCREENSHOT.replace(/\.png$/, "-light.png")) });
      await page.emulateMedia({ colorScheme: "dark" });
    }
    await menu.getByRole("menuitem", { name: "List objects: outgoing references" }).click();
    await page.locator("tbody tr").first().getByText(told[1]![0]!).waitFor();
    expect(await active.innerText()).toBe("References ClassLoaders$AppClassLoader");

    // The keys: down to the next bar, Enter lists the object.
    await page.getByRole("tab", { name: "Overview" }).click();
    await rows.nth(0).focus();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    expect(await rows.nth(2).getAttribute("aria-selected")).toBe("true");
    await page.keyboard.press("Enter");
    await page.locator("tbody tr").first().getByText(told[2]![0]!).waitFor();

    // The links open the other screens.
    await page.getByRole("tab", { name: "Overview" }).click();
    await page.getByRole("button", { name: "Open dominator tree" }).click();
    await page.locator("tbody tr").first().getByText(told[0]![0]!).waitFor();
    expect(await active.innerText()).toBe("Dominator tree");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the histogram groups its classes, filters them and shows each row's share of the heap", async () => {
  const { MNEMOSYNE_CLI, HISTOGRAM_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await openHistogram(page);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });

    const shot = async (name: string) => {
      if (HISTOGRAM_SCREENSHOT) await page.screenshot({ path: resolve(HISTOGRAM_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };
    /** Class, objects, shallow size and share of each row in the page. */
    const texts = () =>
      rows.evaluateAll((all) =>
        all.map((row) =>
          [...row.querySelectorAll("td")]
            // The retained column is test 17's.
            .filter((cell) => !cell.querySelector(".wb-calculate"))
            .map((cell) => cell.querySelector(".wb-class")?.getAttribute("title") ?? cell.textContent!),
        ),
      );
    const USED_HEAP = 5_653_648;
    const cells = (name: string, objects: number, shallow: number) => [
      name,
      count(objects),
      sizeCell(shallow),
      `${sharePercent([shallow, USED_HEAP]).toFixed(1)}%`,
    ];
    /** The rows `run` prints, as the table writes them. */
    const told = (args: string[]) =>
      cliRows(args).map((line) => {
        const [name, objects, shallow] = line.split(" | ");
        return cells(name!, Number(objects), Number(shallow));
      });
    const shows = async (expected: string[][]) => {
      await page.waitForFunction(
        ([name, objects]) => {
          const row = document.querySelector("tbody tr[aria-selected]");
          return row?.querySelector(".wb-class")?.getAttribute("title") === name && row.children[1]?.textContent === objects;
        },
        expected[0]!,
        { timeout: 30_000 },
      );
      expect((await texts()).slice(0, expected.length)).toEqual(expected);
    };
    const groups = page.getByRole("group", { name: "Group by" });
    const pressed = () => groups.locator('[aria-pressed="true"]').innerText();
    const group = (label: string) => groups.getByRole("button", { name: label, exact: true }).click();

    // By class, largest shallow size first, with the numbers of the spec.
    await shows(told(["--limit", "8", "histogram"]));
    expect((await texts())[0]).toEqual(cells("byte[]", 10_325, 3_857_160));
    expect(await pressed()).toBe("Class");
    expect(await page.locator('th[aria-sort="descending"]').getAttribute("data-column")).toBe("shallow_size");
    expect(await page.getByRole("textbox", { name: "Filter Class" }).count()).toBe(1);
    await shot("");

    // The toolbar filter is the class filter.
    const filter = page.getByRole("textbox", { name: "Filter Class" });
    await page.keyboard.press("Control+f");
    await page.keyboard.type("DumpSet\\$Node$|^java\\.lang\\.String$");
    await page.keyboard.press("Enter");
    await shows([cells("DumpSet$Node", 20_000, 480_000), cells("java.lang.String", 8_238, 197_712)]);
    expect(await rows.count()).toBe(2);
    expect(await page.locator("tfoot").innerText()).toContain("Total of 2 filtered rows");
    expect(await page.locator("footer").innerText()).toContain("2 of 863 rows");
    await shot("-filter");
    await filter.fill("(");
    await filter.press("Enter");
    await page.getByRole("alert").first().waitFor();
    expect(await rows.count()).toBe(2);
    await filter.fill("");
    await filter.press("Enter");
    await shows(told(["--limit", "3", "histogram"]));

    // Each grouping takes the tab's place and keeps its name apart.
    const tabs = () => page.getByRole("tab").allInnerTexts();
    await group("Class loader");
    await shows(told(["--limit", "3", "histogram", "-by_class_loader"]));
    expect(await texts()).toEqual([
      cells("<bootstrap>", 32_047, 5_134_968),
      expect.arrayContaining(["22,011", sizeCell(518_664)]),
      expect.arrayContaining(["1", "16 B"]),
    ]);
    expect(await tabs()).toEqual(["Overview", "Histogram by class loader"]);
    expect(await pressed()).toBe("Class loader");

    await group("Superclass");
    await shows([cells("java.lang.Object", 54_059, USED_HEAP)]);
    expect(await rows.count()).toBe(1);
    await page.getByRole("button", { name: "Open row" }).first().click();
    await page.locator('tbody tr[aria-level="2"]').first().waitFor();

    await group("Package");
    await shows(told(["--limit", "5", "histogram", "-by_package"]));
    expect(await tabs()).toEqual(["Overview", "Histogram by package"]);
    await shot("-package");

    // A grouping seen before is shown again without a new run.
    const runs: string[] = [];
    page.on("request", (sent) => sent.url().includes("/invoke/run_query") && runs.push(sent.url()));
    await group("Class");
    await shows(told(["--limit", "3", "histogram"]));
    expect(await tabs()).toEqual(["Overview", "Histogram"]);
    expect(runs).toEqual([]);

    // A histogram of selected rows is grouped as well, and says what it is of.
    await rows.first().click({ button: "right" });
    await page.getByRole("menuitem", { name: /^Histogram/ }).click();
    await page.waitForFunction(() => document.querySelectorAll("tbody tr[aria-selected]").length === 1);
    await group("Package");
    await shows([cells("byte[]", 10_325, 3_857_160)]);
    expect((await tabs()).at(-1)).toBe("Histogram byte[] by package");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the histogram works out retained sizes on request, as an estimate or exactly", async () => {
  const { MNEMOSYNE_CLI, RETAINED_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    // Every size the host gave. `held` keeps the next request waiting.
    const given: { bytes: number; atLeast: boolean }[] = [];
    let asked = 0;
    let held = Promise.resolve();
    await page.route("**/invoke/calculate_retained", async (route) => {
      asked += 1;
      await held;
      const response = await route.fetch();
      const body = await response.text();
      // The local server answers in JSON lines: progress, then `ok` or `error`.
      given.push(...(JSON.parse(body.trim().split("\n").at(-1)!).ok?.data ?? []));
      await route.fulfill({ response, body });
    });
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await openHistogram(page);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });
    const shot = async (name: string) => {
      if (RETAINED_SCREENSHOT) await page.screenshot({ path: resolve(RETAINED_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };
    /** The class and retained cells of each row in the page. */
    const retained = () =>
      rows.evaluateAll((all) =>
        all.map((row) => [row.querySelector(".wb-class")!.getAttribute("title")!, row.children[3]!.textContent!]),
      );
    const filter = page.getByRole("textbox", { name: "Filter Class" });
    const apply = async (pattern: string, shown: number) => {
      await filter.fill(pattern);
      await filter.press("Enter");
      await page.waitForFunction((count) => document.querySelectorAll("tbody tr[aria-selected]").length === count, shown);
    };
    const until = async (count: number) => {
      for (let tries = 0; given.length < count && tries < 300; tries += 1) await Bun.sleep(50);
      await page.locator(".wb-running").waitFor({ state: "detached" });
      expect(given.length).toBe(count);
    };

    await apply("^(byte\\[\\]|java\\.lang\\.String|DumpSet\\$Value|DumpSet\\$Leaf)$", 4);
    const names = (await retained()).map(([name]) => name!);
    expect(names).toEqual(["byte[]", "java.lang.String", "DumpSet$Value", "DumpSet$Leaf"]);
    expect((await retained()).map(([, size]) => size)).toEqual(["Calculate", "Calculate", "Calculate", "Calculate"]);

    // The estimate: one walk, MAT's numbers and those of `-min_retained_size`.
    await page.getByRole("button", { name: "Calculate shown" }).click();
    await until(4);
    const estimates = [3_857_160, 3_611_360, 172_992, 361_632];
    expect(given.map((size) => size.bytes)).toEqual(estimates);
    const told = cliRows(["--limit", "100000", "histogram", "-min_retained_size"]).map((line) => line.split(" | "));
    expect(names.map((name) => Number(told.find((row) => row[0] === name)![3]))).toEqual(estimates);
    expect((await retained()).map(([, size]) => size)).toEqual(estimates.map((bytes) => `≥ ${sizeCell(bytes)}`));
    expect(await rows.first().locator("td").last().innerText()).toBe(`≥ ${sharePercent([3_857_160, 5_653_648]).toFixed(1)}%`);
    await shot("-estimate");

    // Exact replaces the estimate, and equals the retained set of the CLI.
    given.length = 0;
    await page.getByRole("button", { name: "Retained: estimate" }).click();
    await page.getByRole("button", { name: "Calculate shown" }).click();
    await until(4);
    // A class row counts its class object too, as MAT's does.
    const measured = names.map((name) =>
      cliRows(["--limit", "100000", "show_retained_set", name, "-include_class_instance"]).reduce(
        (sum, line) => sum + Number(line.split(" | ")[2]),
        0,
      ),
    );
    expect(given.map((size) => size.bytes)).toEqual(measured);
    expect(given.map((size) => size.atLeast)).toEqual([false, false, false, false]);
    expect((await retained()).map(([, size]) => size)).toEqual(measured.map((bytes) => sizeCell(bytes)));
    await shot("-exact");

    // Sorting uses the sizes, largest first.
    await page.locator("thead").getByRole("button", { name: "Retained" }).click();
    await page.locator('th[data-column="retained_size"][aria-sort="descending"]').waitFor();
    const order = names.map((name, at) => ({ name, bytes: measured[at]! })).sort((a, b) => b.bytes - a.bytes);
    await page.waitForFunction(
      (third) => document.querySelectorAll("tbody tr[aria-selected] .wb-class")[2]?.getAttribute("title") === third,
      order[2]!.name,
    );
    expect((await retained()).map(([name]) => name)).toEqual(order.map((row) => row.name));

    // A cell's button asks for its row alone; with rows selected, for those.
    await page.locator("thead").getByRole("button", { name: "Retained" }).click();
    await page.locator('th[data-column="retained_size"][aria-sort="ascending"]').waitFor();
    await apply("^DumpSet\\$(Node|Empty)$", 2);
    given.length = 0;
    await rows.first().getByRole("button", { name: "Calculate" }).click();
    await until(1);
    expect(await rows.getByRole("button", { name: "Calculate" }).count()).toBe(1);
    await rows.first().click();
    await rows.nth(1).click({ modifiers: ["Shift"] });
    expect(await page.getByRole("button", { name: "Calculate 2 selected" }).count()).toBe(1);

    // A group is measured as the objects under it.
    await filter.fill("");
    await filter.press("Enter");
    await page.getByRole("group", { name: "Group by" }).getByRole("button", { name: "Package" }).click();
    await apply("^java$", 1);
    given.length = 0;
    await rows.first().getByRole("button", { name: "Calculate" }).click();
    await until(1);
    const group = cliRows(["--limit", "100000", "show_retained_set", "java\\..*"]);
    expect(given[0]!.bytes).toBe(group.reduce((sum, line) => sum + Number(line.split(" | ")[2]), 0));

    // Cancel stops after the row being measured: no other row is asked for.
    await page.getByRole("group", { name: "Group by" }).getByRole("button", { name: "Class", exact: true }).click();
    await filter.fill("");
    await filter.press("Enter");
    await apply("^java\\.util\\.HashMap(\\$Node)?$", 2);
    asked = 0;
    let release = () => {};
    held = new Promise<void>((done) => (release = done));
    await page.getByRole("button", { name: /^Calculate (shown|2 selected)$/ }).click();
    await page.getByText("Calculating retained size, 0 of 2").waitFor();
    await shot("-running");
    await page.locator(".wb-running").getByRole("button", { name: "Cancel" }).click();
    release();
    await page.locator(".wb-running").waitFor({ state: "detached" });
    expect(asked).toBe(1);
    expect(await page.getByRole("alert").count()).toBe(0);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

// P2-10, P2-11. Takes DUMP (generated-compressed.hprof), OBJECTS, MNEMOSYNE_WEB and
// MNEMOSYNE_CLI; REFERENCES_SCREENSHOT keeps pictures.
test("an object list opens to what its objects reference and what references them", async () => {
  const { MNEMOSYNE_CLI, REFERENCES_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await page.getByRole("button", { name: "Open histogram" }).waitFor({ timeout: 60_000 });
    const shot = async (name: string) => {
      if (REFERENCES_SCREENSHOT) await page.screenshot({ path: resolve(REFERENCES_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };
    const openAddress = async (address: string) => {
      await page.getByRole("button", { name: "Run a query" }).click();
      await page.getByRole("combobox").fill(address);
      await page.keyboard.press("Enter");
    };
    const menuItem = async (name: string) => {
      await page.getByRole("menuitem", { name }).click();
    };
    /** The addresses under object `address`, as the CLI gives them. */
    const below = (address: string, inbound: boolean) =>
      cliRows(["--expand", "1", "list_objects", ...(inbound ? ["-inbound"] : []), address]).map(
        (line) => line.split(" | ")[0]!,
      );

    // The spec's node: one object, both directions.
    await openAddress("0xF0800170");
    const data = page.locator("tbody tr[aria-selected]");
    await data.first().waitFor();
    await data.first().click({ button: "right" });
    await menuItem("List objects: outgoing references");
    const tab = page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true });
    expect(await tab.innerText()).toMatch(/^References /);
    const pane = (name: string) => page.getByRole("region", { name }).locator("tbody tr[aria-selected]");
    const incoming = pane("Incoming");
    const outgoing = pane("Outgoing");
    await outgoing.nth(1).waitFor();
    await incoming.nth(1).waitFor();
    expect(below("0xF0800170", true)).toEqual(["0xF0B012C0"]);
    expect(below("0xF0800170", false)).toEqual(["0xF08074C0"]);
    expect(await incoming.count()).toBe(2);
    const referrer = await incoming.nth(1).innerText();
    expect(referrer).toContain("next");
    expect(referrer).toContain("@ 0xF0B012C0");
    expect(referrer.split("\t").slice(1)).toEqual(["24 B", "48 B"]);
    expect(await outgoing.count()).toBe(2);
    expect(await outgoing.nth(1).innerText()).toContain("<class>");
    expect(await outgoing.nth(1).innerText()).toContain("@ 0xF08074C0");
    await shot("");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    await page.emulateMedia({ colorScheme: "dark" });

    // A row of either pane opens further, and is then the one selected.
    await incoming.nth(1).getByRole("button", { name: "Open row" }).click();
    await incoming.nth(2).waitFor();
    expect(await incoming.nth(2).innerText()).toContain(`@ ${below("0xF0B012C0", true)[0]}`);
    // The keys open and close rows too.
    await outgoing.nth(1).click();
    expect(await outgoing.nth(1).getAttribute("aria-selected")).toBe("true");
    await page.keyboard.press("ArrowRight");
    await outgoing.nth(2).waitFor();
    await page.keyboard.press("ArrowLeft");
    expect(await outgoing.count()).toBe(2);

    // A class object: static fields by name, and 25 of many referrers.
    await openAddress("0xF0800000");
    await page.getByRole("tab", { name: /^List objects 0xF0800000/i }).waitFor();
    await data.first().getByRole("button", { name: "Open row" }).click();
    await data.nth(5).waitFor();
    const statics = await data.allInnerTexts();
    expect(statics.length).toBe(1 + below("0xF0800000", false).length);
    for (const field of ["<class>", "<super>", "<classloader>"]) expect(statics.join("\n")).toContain(field);
    const names = await page.locator(".wb-field").allInnerTexts();
    expect(names).toEqual(["<class>", "<super>", "<classloader>", "ROOTS", "<resolved_references>"]);
    await shot("-statics");

    await openAddress("0xF08074C0");
    await page.getByRole("tab", { name: /^List objects 0xF08074C0/i }).waitFor();
    await data.first().click({ button: "right" });
    await menuItem("List objects: incoming references");
    await incoming.nth(1).waitFor();
    const end = () =>
      page.getByRole("region", { name: "Incoming" }).locator(".wb-scroll").evaluate((box) => (box.scrollTop = box.scrollHeight));
    const referrers = below("0xF08074C0", true);
    expect(referrers.length).toBe(20_001);
    await end();
    await page.getByText(`@ ${referrers[24]}`).waitFor();
    await page.getByRole("button", { name: "Show 50 more of 19,976" }).click();
    await end();
    await page.getByRole("button", { name: "Show 50 more of 19,926" }).waitFor();
    await page.getByText(`@ ${referrers[74]}`).waitFor();
    await shot("-more");

    // Array places, and the text of strings, under a list of many rows.
    await openAddress("list_objects java.lang.String");
    await page.getByRole("contentinfo").getByText("8,238 of 8,238 rows").waitFor({ timeout: 30_000 });
    await page.locator(".wb-value").first().waitFor();
    await data.nth(1).getByRole("button", { name: "Open row" }).click();
    await page.locator(".wb-field").nth(1).waitFor();
    const under = (await data.nth(2).innerText()) + (await data.nth(3).innerText());
    expect(under).toContain("<class>");
    expect(under).toContain("value");
    // The rows after the open one are still the list's.
    await data.first().click();
    await page.locator(".wb-result .wb-scroll").evaluate((box) => (box.scrollTop = box.scrollHeight));
    const last = cliRows(["list_objects", "java.lang.String"]).at(-1)!.split(" | ")[0]!;
    await page.locator("tbody").getByText(`@ ${last}`).waitFor();
    await shot("-strings");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("objects are shown by class, by what they reference and by what references them", async () => {
  const { MNEMOSYNE_CLI, CLASSES_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await page.getByRole("button", { name: "Open histogram" }).waitFor({ timeout: 60_000 });
    const shot = async (name: string) => {
      if (CLASSES_SCREENSHOT) await page.screenshot({ path: resolve(CLASSES_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };
    const data = page.locator("tbody tr[aria-selected]");
    /** A row's cells as the CLI writes them: class, objects, bytes, seen. */
    const shown = async (at: number) =>
      (await data.nth(at).innerText()).split("\t").map((cell) => cell.replace(/[▸▾\n]/g, "").trim());
    const expected = (args: string[], at: number) => {
      const [name, objects, , seen] = cliRows(args)[at]!.split("|").map((cell) => cell.trim());
      return [name, Number(objects).toLocaleString("en-US"), seen];
    };
    const same = async (at: number, args: string[], line: number) => {
      const [name, objects, , seen = ""] = await shown(at);
      expect([name, objects, seen]).toEqual(expected(args, line));
    };
    const open = (at: number) => data.nth(at).getByRole("button", { name: "Open row" }).click();

    // From the palette: what the strings hold.
    await page.getByRole("button", { name: "Run a query" }).click();
    await page.getByRole("combobox").fill("class_references java.lang.String");
    await page.keyboard.press("Enter");
    await data.first().waitFor();
    expect(await data.count()).toBe(1);
    await same(0, ["class_references", "java.lang.String"], 0);
    await open(0);
    await data.nth(2).waitFor();
    const held = ["--expand", "1", "class_references", "java.lang.String"];
    await same(1, held, 0);
    await same(2, held, 1);
    expect((await shown(1)).slice(0, 2)).toEqual(["byte[]", "8,230"]);
    await shot("-outgoing");

    // From the menu of a row: what holds them, level by level.
    await data.first().click({ button: "right" });
    await page.getByRole("menuitem", { name: "Class references: incoming references" }).click();
    await page.getByRole("contentinfo").getByText("1 of 1 rows").waitFor();
    await data.first().waitFor();
    await page.waitForFunction(() => document.querySelectorAll("tbody tr[aria-selected]").length === 1);
    await open(0);
    const holders = ["--expand", "1", "class_references", "-inbound", "java.lang.String"];
    expect(cliRows(holders).length).toBe(81);
    await page.getByRole("button", { name: "Show 50 more of 56" }).waitFor();
    await same(1, holders, 0);
    await same(2, holders, 1);
    // The second class of holders, opened: its own class is among theirs again.
    await open(2);
    const again = ["--expand", "1,2", "class_references", "-inbound", "java.lang.String"];
    await page.locator("tbody").getByText("seen above").waitFor();
    await same(4, again, 1);
    expect((await shown(4))[3]).toBe("seen above");
    await shot("");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");

    // A row stands for its objects: listing it gives that many.
    const held_by = (await shown(2))[1]!;
    await data.nth(2).click();
    await page.keyboard.press("Enter");
    await page.getByRole("contentinfo").getByText(`${held_by} of ${held_by} rows`).waitFor();
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
  }
}, 120_000);

// P2-13. Takes DUMP (generated-compressed.hprof), OBJECTS, MNEMOSYNE_WEB and
// MNEMOSYNE_CLI; INSPECTOR_SCREENSHOT keeps pictures.
test("the inspector says what the selected object is, and its references take the row menu", async () => {
  const { MNEMOSYNE_CLI, INSPECTOR_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await page.getByRole("button", { name: "Open histogram" }).waitFor({ timeout: 60_000 });
    const shot = async (name: string) => {
      if (INSPECTOR_SCREENSHOT) await page.screenshot({ path: resolve(INSPECTOR_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };
    const inspector = page.getByRole("complementary", { name: "Inspector" });
    const data = page.locator("tbody tr[aria-selected]:visible");
    const openAddress = async (address: string) => {
      await page.getByRole("button", { name: "Run a query" }).click();
      await page.getByRole("combobox").fill(address);
      await page.keyboard.press("Enter");
      await data.first().filter({ hasText: address }).waitFor();
      await data.first().click();
      await inspector.getByText(`@ ${address}`).waitFor();
    };
    /** The rows of section `row` of `object_info`, as the CLI gives them. */
    const section = (address: string, row: string) =>
      cliRows(["--expand", row, "--limit", "100", "object_info", address]).map((line) => line.split(" | "));
    const fields = inspector.locator(".wb-fields-table tr");
    /** The fields shown, as type, name and value. */
    const shown = async () =>
      Promise.all((await fields.all()).map(async (row) => row.locator("td").allInnerTexts()));
    const fact = (name: string) => inspector.locator(".wb-facts > div").filter({ hasText: name }).locator("dd");
    const tab = (name: string) => inspector.getByRole("tab", { name });

    await inspector.getByText("Select a row to inspect it.").waitFor();

    // The spec's node.
    await openAddress("0xF0B012C0");
    expect(await inspector.getByRole("heading").innerText()).toBe("DumpSet$Node");
    expect(await fact("Shallow size").innerText()).toBe("24 B");
    expect(await fact("Retained size").innerText()).toBe("48 B");
    expect(await fact("Superclass").textContent()).toBe("java.lang.Object");
    expect(await fact("GC root").innerText()).toBe("not a GC root");
    expect(await tab("Attributes").getAttribute("aria-selected")).toBe("true");
    await fields.nth(1).waitFor();
    // Row 8 of the CLI's answer is the attributes.
    expect((await shown()).map(([type, name]) => [type, name])).toEqual(
      section("0xF0B012C0", "8").map(([name, type]) => [type, name]),
    );
    expect((await shown()).find(([, name]) => name === "id")![2]).toBe("1");
    const next = inspector.getByTitle("DumpSet$Node @ 0xF0800170");
    expect(await next.count()).toBe(1);
    await shot("");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    await page.emulateMedia({ colorScheme: "dark" });

    // Statics, hierarchy and value.
    await tab("Statics").click();
    await fields.first().waitFor();
    expect((await shown()).map(([, name]) => name)).toEqual(section("0xF0B012C0", "9").map(([name]) => name!));
    await tab("Class hierarchy").click();
    await fields.nth(1).waitFor();
    expect((await shown()).map(([, , value]) => value!.replace(/\n/g, ""))).toEqual(["java.lang.Object", "DumpSet$Node"]);
    await tab("Value").click();
    await inspector.getByText("This object has no text value.").waitFor();
    await tab("Attributes").click();

    // A reference is selected by a click and takes the row menu, also by key.
    await next.click();
    expect(await next.getAttribute("aria-pressed")).toBe("true");
    await next.press("Shift+F10");
    expect(await page.getByRole("menuitem", { name: "Object info" }).count()).toBe(1);
    await page.keyboard.press("Escape");
    // Enter lists the object it names.
    await next.press("Enter");
    await data.first().filter({ hasText: "0xF0800170" }).waitFor();

    // The class object, from its link: statics first, and its instances.
    await openAddress("0xF0B012C0");
    await fact("Class").first().getByRole("button").click({ button: "right" });
    await page.getByRole("menuitem", { name: "List objects: outgoing references" }).click();
    await page.getByRole("tab", { name: "References 0xF08074C0" }).waitFor();
    await data.first().click();
    await inspector.getByText("20,000 instances").waitFor();
    expect(await inspector.getByRole("heading").innerText()).toBe("class DumpSet$Node");
    expect(await tab("Attributes").getAttribute("aria-selected")).toBe("true"); // picked above
    expect(await fact("Shallow size").innerText()).toBe("0 B");
    // The class declares no static field, so it lists none.
    await tab("Statics").click();
    await inspector.getByText("None.").waitFor();

    // A class with statics of several types lists its own.
    const [long] = cliRows(["--limit", "1", "list_objects", "java.lang.Long"])[0]!.split(" | ");
    await openAddress(long!);
    await fact("Class").first().getByRole("button").press("Enter");
    const longClass = cliRows(["object_info", long!]).find((line) => line.startsWith("class |"))!.split(" | ")[3]!;
    await data.first().filter({ hasText: longClass }).waitFor();
    await data.first().click();
    await inspector.getByText(`@ ${longClass}`).waitFor();
    await fields.first().waitFor();
    expect((await shown()).map(([type, name]) => [type, name])).toEqual(
      section(longClass, "10").map(([name, type]) => [type, name]),
    );
    await shot("-statics");

    // A long array: 25 elements, then more.
    const [array] = cliRows(["--limit", "1", "list_objects", "byte\\[\\]"])[0]!.split(" | ");
    await openAddress(array!);
    await tab("Attributes").click();
    await fields.nth(24).waitFor();
    expect(await fields.count()).toBe(25);
    await inspector.getByRole("button", { name: /^Show more of / }).click();
    await fields.nth(49).waitFor();
    expect(await fields.count()).toBe(50);
    expect((await shown()).map(([, name, value]) => [name, value])).toEqual(
      section(array!, "8").slice(0, 50).map(([name, , value]) => [name, value]),
    );
    await shot("-array");

    // A string has its text.
    const [text] = cliRows(["--limit", "1", "list_objects", "java.lang.String"])[0]!.split(" | ");
    await openAddress(text!);
    await tab("Value").click();
    const value = cliRows(["object_info", text!]).find((line) => line.startsWith("value |"))!.split(" | ")[2]!;
    await inspector.locator(".wb-text").waitFor();
    expect(await inspector.locator(".wb-text").innerText()).toBe(value);

    // A histogram row stands for its class; a group of classes says how many objects.
    await page.getByRole("tab", { name: "Overview" }).click();
    await page.getByRole("button", { name: "Open histogram" }).click();
    await data.nth(1).waitFor();
    await data.first().click();
    await data.nth(1).click({ modifiers: ["Shift"] });
    await inspector.getByText("Inspector · last selected of 2").waitFor();
    const [, second] = cliRows(["--limit", "2", "histogram"]).map((line) => line.split(" | ")[0]!);
    await inspector.getByRole("heading").filter({ hasText: "class " }).waitFor();
    expect(await inspector.getByRole("heading").getAttribute("title")).toBe(`class ${second}`);
    await shot("-histogram");
    await page.getByRole("group", { name: "Group by" }).getByRole("button", { name: "Package" }).click();
    // A package row stands for all the objects under it, as the row counts them.
    const group = data.filter({ has: page.getByText("java", { exact: true }) });
    await group.click();
    const counted = (await group.locator("td").nth(1).innerText()).trim();
    await inspector.getByText(`${counted} objects`, { exact: true }).waitFor();
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the dominator tree shows what keeps objects alive, as objects or grouped", async () => {
  const { MNEMOSYNE_CLI, DOMINATOR_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await page.getByRole("button", { name: "Open dominator tree" }).click({ timeout: 60_000 });
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });
    const shot = async (name: string) => {
      if (DOMINATOR_SCREENSHOT) await page.screenshot({ path: resolve(DOMINATOR_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };

    /** Name, address, objects and retained size of each row of a level, as the page writes them. */
    const shown = (level: number) =>
      page.locator(`tbody tr[aria-selected][aria-level="${level}"]`).evaluateAll((all) =>
        all.map((row) => {
          const object = row.querySelector(".wb-object")!;
          const grouped = row.closest("table")!.querySelector('th[data-column="objects"]') !== null;
          const cells = [...row.querySelectorAll("td")].map((cell) => cell.textContent!.trim());
          return [
            object.querySelector(".wb-class")!.getAttribute("title")!,
            object.querySelector("i:not(.wb-class i):not(.wb-roots)")?.textContent?.slice(2) ?? "",
            ...(grouped ? [cells[1]!] : []),
            cells[grouped ? 3 : 2]!,
          ];
        }),
      );
    /** The same of the rows `run` prints. */
    const told = (args: string[]) =>
      cliRows(args).map((line) => {
        const cells = line.split(" | ");
        const grouped = cells.length === 6;
        return [
          cells[1]!,
          cells[0] === "null" ? "" : cells[0]!,
          ...(grouped ? [count(Number(cells[2]))] : []),
          sizeCell(Number(cells[grouped ? 4 : 3])),
        ];
      });
    const shows = async (level: number, expected: string[][]) => {
      await page.waitForFunction(
        ([level, name]) =>
          document.querySelector(`tbody tr[aria-level="${level}"] .wb-class`)?.getAttribute("title") === name,
        [level, expected[0]![0]!] as const,
        { timeout: 30_000 },
      );
      expect((await shown(level)).slice(0, expected.length)).toEqual(expected);
    };
    const groups = page.getByRole("group", { name: "Show as" });
    const group = (label: string) => groups.getByRole("button", { name: label, exact: true }).click();
    const pressed = () => groups.locator('[aria-pressed="true"]').innerText();
    const open = (row: number) => rows.nth(row).getByRole("button", { name: "Open row" }).click();

    // Objects: what nothing else dominates, largest retained first.
    await shows(1, told(["--limit", "8", "dominator_tree"]));
    expect(await pressed()).toBe("Objects");
    expect(await page.locator('th[aria-sort="descending"]').getAttribute("data-column")).toBe("retained_size");
    expect(await page.locator("th", { hasText: "Object" }).count()).toBe(1);

    // A row under another starts with the field that holds it.
    await open(0);
    await shows(2, told(["--expand", "1", "--limit", "8", "dominator_tree"]));
    const held = page.locator('tbody tr[aria-level="2"]').first();
    const holder = await held.locator(".wb-field").innerText();
    const child = (await shown(2))[0]![1]!;
    const [top] = cliRows(["--limit", "1", "dominator_tree"]);
    const referenced = cliRows(["--expand", "10", "object_info", top!.split(" | ")[0]!]);
    expect(referenced.some((line) => line.startsWith(`${holder} |`) && line.includes(child))).toBe(true);
    // Every row is one line high, whatever a string holds.
    const heights = await rows.evaluateAll((all) => all.map((row) => row.getBoundingClientRect().height));
    expect(new Set(heights).size).toBe(1);
    await shot("");

    // By class: the numbers of the spec, and what a class dominates by class.
    await group("Class");
    await shows(1, told(["--limit", "8", "dominator_tree", "-by_class"]));
    expect((await shown(1))[0]).toEqual(["java.lang.Class", "", "825", sizeCell(3_825_808)]);
    await open(0);
    await shows(2, told(["--expand", "1", "--limit", "5", "dominator_tree", "-by_class"]));
    await shot("-class");

    // A group stands for its objects.
    await rows.first().click({ button: "right" });
    await page.getByRole("menuitem", { name: /^List objects$|outgoing/ }).first().click();
    await page.waitForFunction(() => document.querySelector("footer")!.textContent!.includes("825"));
    await page.getByRole("tab", { name: "Dominator tree by class" }).click();

    // By class loader: loaders, then classes, then objects.
    await group("Class loader");
    await shows(1, told(["dominator_tree", "-by_class_loader"]));
    expect(await rows.count()).toBe(4);
    await open(1);
    await shows(2, told(["--expand", "2", "--limit", "5", "dominator_tree", "-by_class_loader"]));
    await open(2);
    await shows(3, told(["--expand", "2,1", "--limit", "5", "dominator_tree", "-by_class_loader"]));
    await shot("-loader");

    // By package, with the filter of the toolbar.
    await group("Package");
    await shows(1, told(["--limit", "8", "dominator_tree", "-by_package"]));
    await shot("-package");
    const filter = page.getByRole("textbox", { name: "Filter Class" });
    await filter.fill("^java");
    await filter.press("Enter");
    await page.waitForFunction(() => document.querySelectorAll("tbody tr[aria-selected]").length === 2);
    expect((await shown(1)).map((row) => row[0])).toEqual(["java", "javax"]);
    await filter.fill("");
    await filter.press("Enter");

    // A grouping seen before is shown again without a new run.
    const runs: string[] = [];
    page.on("request", (sent) => sent.url().includes("/invoke/run_query") && runs.push(sent.url()));
    await group("Objects");
    await shows(1, told(["--limit", "3", "dominator_tree"]));
    expect(runs).toEqual([]);
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("selected objects open in the dominator tree, as objects or grouped", async () => {
  const { MNEMOSYNE_CLI, DOMINATOR_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await openHistogram(page);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });

    /** The retained size of each row in view, as the page writes it. */
    const retained = (expected: string[]) =>
      page.waitForFunction(
        (expected) =>
          expected.every((size, at) => {
            const row = document.querySelectorAll('tbody tr[aria-selected][aria-level="1"]')[at];
            return row && [...row.querySelectorAll("td")].some((cell) => cell.textContent!.trim() === size);
          }),
        expected,
        { timeout: 30_000 },
      );
    const sizes = (args: string[], cell: number) =>
      cliRows(args).map((line) => sizeCell(Number(line.split(" | ")[cell])));

    // The key of the menu entry, on the row of a class.
    await rows.filter({ has: page.locator('.wb-class[title="java.lang.String"]') }).click();
    await page.keyboard.press("t");
    const flat = sizes(["--limit", "5", "show_dominator_tree", "java.lang.String"], 3);
    expect(flat.slice(0, 2)).toEqual([sizeCell(1_650_040), sizeCell(1_400_040)]);
    await retained(flat);
    expect(await page.locator('th[aria-sort="descending"]').getAttribute("data-column")).toBe("retained_size");
    // Rows open to what they dominate.
    await rows.first().getByRole("button", { name: "Open row" }).click();
    await page.locator('tbody tr[aria-level="2"]').first().waitFor({ timeout: 30_000 });
    if (DOMINATOR_SCREENSHOT) await page.screenshot({ path: resolve(DOMINATOR_SCREENSHOT) });

    // Grouping keeps the same objects.
    const groups = page.getByRole("group", { name: "Show as" });
    await groups.getByRole("button", { name: "Class", exact: true }).click();
    await retained(sizes(["show_dominator_tree", "-by_class", "java.lang.String"], 4));
    expect(await rows.count()).toBe(1);
    expect(await rows.first().innerText()).toContain(count(8238));
    if (DOMINATOR_SCREENSHOT) await page.screenshot({ path: resolve(DOMINATOR_SCREENSHOT.replace(/\.png$/, "-class.png")) });
    await groups.getByRole("button", { name: "Objects", exact: true }).click();
    await retained(flat);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("immediate dominators count what directly keeps a set, and each row gives both of its sets", async () => {
  const { MNEMOSYNE_CLI, DOMINATOR_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await openHistogram(page);
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    const data = page.locator("tbody tr[aria-selected]");
    const row = (name: string) => data.filter({ has: page.getByTitle(name, { exact: true }) });
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    const menu = page.getByRole("menu", { name: "Queries for the selected rows" });
    const group = (name: string) => menu.getByRole("group", { name, exact: true });
    const shot = async (name: string) => {
      if (DOMINATOR_SCREENSHOT) await page.screenshot({ path: resolve(DOMINATOR_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };

    // D asks it of the selected row.
    await row("java.lang.String").click();
    await page.keyboard.press("d");
    await status.getByText("2 of 2 rows").waitFor({ timeout: 30_000 });
    expect(await tabs.last().innerText()).toBe("Immediate dominators String");
    for (const line of cliRows(["immediate_dominators", "java.lang.String"])) {
      const [name, ...numbers] = line.split(" | ");
      const text = await row(name!).innerText();
      expect(text).toContain(Number(numbers[1]).toLocaleString("en-US"));
    }
    await shot("-immediate");

    // A row offers its dominators and what they dominate.
    await row("DumpSet$OwnLoader").click({ button: "right" });
    await menu.waitFor();
    await shot("-immediate-menu");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-immediate-menu-light");
    await page.emulateMedia({ colorScheme: "dark" });
    await group("Dominated objects").getByRole("menuitem", { name: "Histogram" }).click();
    await status.getByText("1 of 1 rows").waitFor({ timeout: 30_000 });
    await row("java.lang.String").waitFor();
    await tabs.filter({ hasText: /^Immediate dominators/ }).click();
    await row("DumpSet$OwnLoader").click({ button: "right" });
    await group("Dominating objects").getByRole("menuitem", { name: "Histogram" }).click();
    await row("DumpSet$OwnLoader").and(page.locator("tr")).waitFor();
    await status.getByText("1 of 1 rows").waitFor({ timeout: 30_000 });

    // What nothing dominates has no dominator to offer.
    await tabs.filter({ hasText: /^Immediate dominators/ }).click();
    await row("<ROOT>").click({ button: "right" });
    await menu.waitFor();
    await shot("-immediate-root");
    expect(await group("Dominating objects").count()).toBe(0);
    await group("Dominated objects").getByRole("menuitem", { name: "Histogram" }).click();
    await status.getByText("1 of 1 rows").waitFor({ timeout: 30_000 });
    await row("java.lang.String").getByText("8,237").waitFor();

    // The dialog has the pattern, and an empty one skips nothing.
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox").fill("immediate_dominators");
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Immediate dominators" });
    const skip = dialog.getByLabel("Skip");
    expect(await skip.inputValue()).toBe("java\\..*|javax\\..*|com\\.sun\\..*|sun\\..*|jdk\\..*");
    await dialog.getByLabel(/^Objects/).fill("byte[]");
    await skip.fill("");
    await shot("-immediate-arguments");
    await dialog.getByRole("button", { name: "Run" }).click();
    const expected = cliRows(["immediate_dominators", "byte[]", "-skip", ""]).length;
    await status.getByText(`${expected} of ${expected} rows`).waitFor({ timeout: 30_000 });
    await row("java.lang.String").getByText("8,222").first().waitFor();
    await shot("-immediate-all");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("paths to GC roots open from a row, and one more is found on request", async () => {
  const { MNEMOSYNE_CLI, PATHS_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await openHistogram(page);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });

    // One object, by its address, and G on its row.
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox").fill("0xf0b8c598");
    await page.keyboard.press("Enter");
    await rows.filter({ hasText: "0xF0B8C598" }).waitFor({ timeout: 30_000 });
    await rows.first().click();
    await page.keyboard.press("g");
    const bar = page.locator(".wb-paths");
    await bar.getByText("1 path found · weak, soft and phantom references excluded").waitFor({ timeout: 30_000 });

    /** Each row as the page has it: its level, link, address and kinds of root. */
    const shown = () =>
      page.evaluate(() =>
        [...document.querySelectorAll("tbody tr[aria-selected]")].map((row) => [
          Number(row.getAttribute("aria-level")) - 1,
          row.querySelector(".wb-field")?.textContent?.replace(/ of$/, "") ?? "",
          row.textContent!.match(/0x[0-9A-F]{8}/)![0],
          row.querySelector(".wb-roots")?.textContent ?? "",
        ]),
      );
    /** The same from `run`, opening every row that has rows under it. */
    const expected = (paths: number) => {
      const under = (path: number[]): (string | number)[][] => {
        const opened = path.length ? ["--expand", path.join(",")] : [];
        return cliRows([...opened, "path2gc", "0xf0b8c598", "-numberOfPaths", String(paths)]).flatMap((line, at) => {
          const cells = line.split("|").map((cell) => cell.trim());
          const row = [path.length, cells.at(-2)!.replace(/ of$/, ""), cells[0]!, cells.at(-1)!];
          return [row, ...under([...path, at + 1])];
        });
      };
      return under([]);
    };
    const one = expected(1);
    expect(one.map((row) => row[1])).toEqual(["", "[220]", "elementData", "ROOTS", "appClass"]);
    expect(await shown()).toEqual(one);
    // The end of the path is selected.
    const selected = page.locator('tbody tr[aria-selected="true"]');
    expect(await selected.innerText()).toContain("0xFFEBBE70");
    expect(await page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true }).innerText()).toStartWith("Paths to GC roots");
    if (PATHS_SCREENSHOT) await page.screenshot({ path: resolve(PATHS_SCREENSHOT) });

    await bar.getByRole("button", { name: "Find next path" }).click();
    await bar.getByText(/^2 paths found · /).waitFor({ timeout: 30_000 });
    const two = expected(2);
    expect(two.map((row) => row[1]).slice(0, 6)).toEqual(["", "[220]", "elementData", "ROOTS", "appClass", "[0]"]);
    await rows.nth(two.length - 1).waitFor();
    // Nothing closed, and the end of the new path is selected.
    expect(await shown()).toEqual(two);
    expect(await selected.innerText()).toContain(String(two.at(-1)![2]));
    expect(String(two.at(-1)![3])).not.toBe("");
    // Every row is an object: its menu offers the queries.
    await selected.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Paths to GC roots" }).waitFor();
    await page.getByRole("menuitem", { name: /^List objects: outgoing/ }).waitFor();
    if (PATHS_SCREENSHOT) await page.screenshot({ path: resolve(PATHS_SCREENSHOT.replace(/\.png$/, "-menu.png")) });
    await page.keyboard.press("Escape");
    await page.emulateMedia({ colorScheme: "light" });
    if (PATHS_SCREENSHOT) await page.screenshot({ path: resolve(PATHS_SCREENSHOT.replace(/\.png$/, "-light.png")) });

    // Gate 13: a filter applied by leaving its box for the button replaces the
    // tab while the search runs. The answer still arrives, and the new paths
    // are not filtered, so the box is empty again.
    const filter = page.locator("thead input").first();
    await filter.fill("a");
    await bar.getByRole("button", { name: "Find next path" }).click();
    await bar.getByText(/^3 paths found · /).waitFor({ timeout: 30_000 });
    await page.locator(".wb-running").waitFor({ state: "detached" });
    expect(await filter.inputValue()).toBe("");
    // The same with the tab closed while it runs, and opened again from the history.
    await filter.fill("a");
    await bar.getByRole("button", { name: "Find next path" }).click();
    await page.getByRole("button", { name: /^Close Paths to GC roots/ }).click();
    await page.getByRole("button", { name: "Back" }).waitFor();
    expect(await page.locator(".wb-running").count()).toBe(0);
    await page.getByRole("button", { name: "History" }).click();
    await page.getByRole("menu", { name: "History" }).getByRole("menuitem", { name: /^Paths to GC roots/ }).click();
    await bar.getByRole("button", { name: "Find next path" }).click();
    await bar.getByText(/^4 paths found · /).waitFor({ timeout: 30_000 });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("paths to GC roots leave out the references that are chosen, and are searched again in place", async () => {
  const { PATHS_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB) throw new Error("set DUMP and MNEMOSYNE_WEB");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await openHistogram(page);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox").fill("0xf0b8c598");
    await page.keyboard.press("Enter");
    await rows.filter({ hasText: "0xF0B8C598" }).waitFor({ timeout: 30_000 });
    const shoot = async (name: string) => {
      if (PATHS_SCREENSHOT) await page.screenshot({ path: resolve(PATHS_SCREENSHOT.replace(/\.png$/, `-${name}.png`)) });
    };

    // From the row's menu, by the keyboard: the submenu, then a choice.
    await rows.first().click({ button: "right" });
    const entry = page.getByRole("menuitem", { name: "Paths to GC roots" });
    await entry.focus();
    await page.keyboard.press("ArrowRight");
    const choices = page.getByRole("menu", { name: "Paths to GC roots" });
    await choices.waitFor();
    expect(await choices.getByRole("menuitem").count()).toBe(10);
    await shoot("choices");
    await page.keyboard.press("ArrowLeft");
    await choices.waitFor({ state: "hidden" });
    await entry.click();
    await choices.getByRole("menuitem", { name: "Exclude weak references", exact: true }).click();
    const bar = page.locator(".wb-paths");
    await bar.getByText("1 path found · weak references excluded").waitFor({ timeout: 30_000 });
    const current = page.getByRole("tablist", { name: "Results" }).getByRole("tab", { selected: true });
    expect(await current.innerText()).toContain("(no weak)");
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    const open = await tabs.count();

    // Changed in place: fields of one's own, which leave no path.
    await bar.getByRole("button", { name: "change" }).click();
    await page.getByRole("menuitem", { name: "Exclude custom fields…" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel("Excludes").fill("java.util.ArrayList:elementData");
    await dialog.getByRole("button", { name: /^Run/ }).click();
    const custom = page.locator(".wb-paths").last();
    await custom.getByText("No path with these exclusions · excluding java.util.ArrayList:elementData").waitFor({ timeout: 30_000 });
    expect(await tabs.count()).toBe(open);
    expect(await current.innerText()).toContain("(custom excludes)");
    // The object itself is the one row left.
    expect(await rows.count()).toBe(1);
    expect(await rows.first().innerText()).toContain("0xF0B8C598");
    expect(await custom.getByRole("button", { name: "Find next path" }).isDisabled()).toBe(true);
    await shoot("none");

    // A choice of the footer takes the tab's place.
    await custom.getByRole("button", { name: "change" }).click();
    await page.getByRole("menuitem", { name: "With all references" }).click();
    await custom.getByText("1 path found · all references followed").waitFor({ timeout: 30_000 });
    expect(await tabs.count()).toBe(open);
    expect(await current.innerText()).toContain("(all references)");
    await shoot("all");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the shortest paths of a set are merged, shown three ways, and give the objects behind a row", async () => {
  const { MNEMOSYNE_CLI, MERGED_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);
    await openHistogram(page);
    const data = page.locator("tbody tr[aria-selected]");
    const row = (name: string) => data.filter({ has: page.getByTitle(name, { exact: true }) });
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    const menu = page.getByRole("menu", { name: "Queries for the selected rows" });
    const bar = page.locator(".wb-paths");
    const show = page.getByRole("group", { name: "Show as" });
    const shot = async (name: string) => {
      if (MERGED_SCREENSHOT) await page.screenshot({ path: resolve(MERGED_SCREENSHOT.replace(/\.png$/, `${name}.png`)) });
    };

    // From the row of a class: the whole group of objects, under the one thread that keeps it.
    await row("DumpSet$Node").click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Merge shortest paths" }).click();
    await bar.getByText("20,000 of 20,000 objects have a path · weak, soft and phantom references excluded").waitFor({
      timeout: 30_000,
    });
    expect(await data.count()).toBe(1);
    const thread = data.first();
    for (const cell of ["0xF081DB08", "Thread", "20,000"]) expect(await thread.innerText()).toContain(cell);
    // It opens to the next step of the paths, by the keyboard.
    await thread.click();
    await page.keyboard.press("ArrowRight");
    await data.nth(1).waitFor({ timeout: 30_000 });
    const opened = await data.count();
    const below = cliRows(["--expand", "1", "merge_shortest_paths", "DumpSet$Node"]);
    expect(opened).toBe(1 + below.length);
    await shot("");
    await page.emulateMedia({ colorScheme: "light" });
    await shot("-light");
    await page.emulateMedia({ colorScheme: "dark" });

    // The same paths by class, from the roots and from the objects.
    await show.getByRole("button", { name: "Classes from roots" }).click();
    await row("java.lang.Thread").getByText("20,000").waitFor({ timeout: 30_000 });
    expect(await tabs.last().innerText()).toBe("Merge shortest paths DumpSet$Node by class");
    await show.getByRole("button", { name: "Classes from objects" }).click();
    await row("DumpSet$Node").getByText("20,000").first().waitFor({ timeout: 30_000 });
    await shot("-classes");

    // A row gives its own objects, or those of the set behind it.
    await show.getByRole("button", { name: "Classes from roots" }).click();
    await row("java.lang.Thread").click({ button: "right" });
    await menu.getByRole("group", { name: "These objects", exact: true }).waitFor();
    await shot("-menu");
    await menu
      .getByRole("group", { name: "Referenced objects", exact: true })
      .getByRole("menuitem", { name: "Histogram" })
      .click();
    await row("DumpSet$Node").getByText("20,000").first().waitFor({ timeout: 30_000 });

    // Leaving out a field cuts the paths, in the tab itself.
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox").fill("merge_shortest_paths");
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Merge shortest paths" });
    await dialog.getByLabel(/^Objects/).fill("DumpSet$Value");
    await dialog.getByRole("button", { name: "Run" }).click();
    await bar.getByText("1,802 of 1,802 objects have a path").waitFor({ timeout: 30_000 });
    const count = await tabs.count();
    await bar.getByRole("button", { name: "change" }).click();
    await page.getByRole("menuitem", { name: "Exclude custom fields…" }).click();
    await dialog.getByLabel("Excludes").fill("java.util.ArrayList:elementData");
    await dialog.getByRole("button", { name: "Run" }).click();
    await bar.getByText("0 of 1,802 objects have a path · excluding java.util.ArrayList:elementData").waitFor({
      timeout: 30_000,
    });
    expect(await tabs.count()).toBe(count);
    await shot("-none");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("merged paths count their search, and another grouping does not search again", async () => {
  const { MERGE_CLASS, MERGE_SCREENSHOT } = process.env;
  if (!BIG || !MNEMOSYNE_WEB || !MERGE_CLASS) throw new Error("set BIG, MNEMOSYNE_WEB and MERGE_CLASS");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(BIG), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    // Every percentage the running query shows, recorded in the page.
    await page.addInitScript(() => {
      const seen: number[] = [];
      Object.assign(window, { runningSeen: seen });
      new MutationObserver(() => {
        const percent = /(\d+)%/.exec(document.querySelector(".wb-running")?.textContent ?? "")?.[1];
        if (percent && Number(percent) !== seen.at(-1)) seen.push(Number(percent));
      }).observe(document, { subtree: true, childList: true, characterData: true });
    });
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page, 300_000);
    await openHistogram(page);
    const row = page.locator("tbody tr[aria-selected]").filter({ has: page.getByTitle(MERGE_CLASS, { exact: true }) });
    const menu = page.getByRole("menu", { name: "Queries for the selected rows" });
    const bar = page.locator(".wb-paths").getByText(/objects have a path/);
    // The percentages of one run, and how long it took.
    const timed = async (start: () => Promise<void>, done: () => Promise<void>) => {
      await page.evaluate(() => ((window as any).runningSeen.length = 0));
      const from = performance.now();
      await start();
      await done();
      const ms = Math.round(performance.now() - from);
      return { ms, seen: (await page.evaluate(() => (window as any).runningSeen)) as number[] };
    };

    await row.click({ button: "right" });
    const searched = await timed(
      async () => {
        await menu.getByRole("menuitem", { name: "Merge shortest paths" }).click();
        if (MERGE_SCREENSHOT) {
          await page.waitForFunction(
            () => /Merge.* \d\d%/.test(document.querySelector(".wb-running")?.textContent ?? ""),
            undefined,
            { timeout: 60_000 },
          );
          await page.screenshot({ path: resolve(MERGE_SCREENSHOT) });
        }
      },
      () => bar.waitFor({ timeout: 120_000 }),
    );
    const show = page.getByRole("group", { name: "Show as" });
    const tabs = page.getByRole("tablist", { name: "Results" }).getByRole("tab");
    const regrouped = await timed(
      () => show.getByRole("button", { name: "Classes from roots" }).click(),
      async () => {
        await tabs.last().filter({ hasText: "by class" }).waitFor({ timeout: 120_000 });
        await bar.waitFor({ timeout: 120_000 });
      },
    );
    console.log(`searched ${searched.ms} ms ${searched.seen}; regrouped ${regrouped.ms} ms ${regrouped.seen}`);
    expect(new Set(searched.seen).size).toBeGreaterThan(50);
    // Grouping again takes none of the search: it is over many times sooner.
    expect(regrouped.ms * 3).toBeLessThan(searched.ms);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 600_000);

test("the retained set of selected objects, plain and with references left out", async () => {
  const { MNEMOSYNE_CLI, RETAINED_SET_SCREENSHOT } = process.env;
  if (!DUMP || !OBJECTS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, OBJECTS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    const status = page.getByRole("contentinfo");
    const data = page.locator("tbody tr[aria-selected]:visible");
    const rowsOf = (count: number) => `${count.toLocaleString("en-US")} of ${count.toLocaleString("en-US")} rows`;
    const ran = async (args: string[]) => {
      const expected = cliRows(["--limit", "100000", ...args]);
      await status.getByText(rowsOf(expected.length)).waitFor({ timeout: 30_000 });
      return expected;
    };
    const shot = async (name: string) => {
      if (RETAINED_SET_SCREENSHOT) await page.screenshot({ path: RETAINED_SET_SCREENSHOT.replace(".png", `${name}.png`) });
    };
    await status.waitFor({ timeout: 30_000 });

    // One list of the heap: the row menu asks for the exclusions first.
    const list = "0xF0823250";
    await runQuery(page, `list_objects ${list}`);
    await status.getByText(rowsOf(1)).waitFor({ timeout: 30_000 });
    await data.first().click({ button: "right" });
    await page.getByRole("menuitem", { name: "Customized retained set…" }).click();
    const dialog = page.getByRole("dialog", { name: "Customized retained set" });
    await dialog.getByText("1 objects, from your selection").or(dialog.getByText("1 object, from your selection")).waitFor();
    const excluded = dialog.getByRole("textbox", { name: "X", exact: true });

    // A class that is not there is said, not ignored.
    await excluded.fill("no.Such:field");
    await dialog.getByRole("button", { name: "Run" }).click();
    await dialog.getByRole("alert").getByText("no class matches 'no.Such:field'").waitFor();

    // The fields of the set's classes are offered, and a press writes one.
    await excluded.fill("");
    const named = dialog.getByRole("group", { name: "Field names for -x" });
    await named.getByRole("button", { name: "java.util.ArrayList:elementData" }).click();
    expect(await excluded.inputValue()).toBe("java.util.ArrayList:elementData");
    await shot("-names");
    await dialog.getByRole("button", { name: "Run" }).click();
    const custom = await ran(["customized_retained_set", list, "-x", "java.util.ArrayList:elementData"]);
    const bytes = custom.find((row) => row.startsWith("byte[] |"))!.split(" | ")[1]!;
    expect(bytes).toBe("220");
    await data.filter({ hasText: "byte[]" }).first().getByText(bytes, { exact: true }).waitFor();
    await page.getByRole("tab", { name: /^Customized retained set .*excluding.*ArrayList:elementData/ }).waitFor();
    await shot("-excluded");

    // Only what hangs from one field of each node, with the set typed in the dialog.
    await page.keyboard.press("Control+k");
    const search = page.getByRole("combobox", { name: "Search queries, commands and classes" });
    await search.fill("show_retained_set");
    await search.press("Shift+Enter");
    const through = page.getByRole("dialog", { name: "Show retained set" });
    await through.getByRole("textbox", { name: /^Objects/ }).fill("DumpSet$Node");
    const next = through.getByRole("group", { name: "Field names for -f" }).getByRole("button", { name: "next" });
    await next.click();
    expect(await next.getAttribute("aria-pressed")).toBe("true");
    await shot("-field-names");
    await through.getByRole("button", { name: "Run" }).click();
    await ran(["show_retained_set", "DumpSet$Node", "-f", "next"]);
    await data.filter({ hasText: "DumpSet$Node" }).getByText("19,999", { exact: true }).waitFor();
    await page.getByRole("tab", { name: /^Show retained set .*only through next/ }).waitFor();
    await shot("-through");
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

// DUMP is generated-compressed.hprof. ROOTS_SCREENSHOT keeps pictures.
test("the GC roots open from a type to its classes, their objects and what they reference", async () => {
  const { MNEMOSYNE_CLI, ROOTS_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await page.getByRole("button", { name: "Open histogram" }).waitFor({ timeout: 60_000 });
    const data = page.locator("tbody tr[aria-selected]");
    const open = (at: number) => data.nth(at).getByRole("button", { name: "Open row" }).click();
    const text = async (at: number) => (await data.nth(at).innerText()).replace(/[▸▾]/g, "").replace(/\s+/g, " ").replace(/\. /g, ".").trim();

    await page.getByRole("button", { name: "Run a query" }).click();
    await page.getByRole("combobox").fill("gc_roots");
    await page.keyboard.press("Enter");
    await data.nth(2).waitFor();
    // MAT's types and counts of this dump.
    expect(await data.count()).toBe(3);
    expect(await text(0)).toStartWith("system class 773 ");
    expect(await text(1)).toStartWith("JNI global 56 ");
    expect(await text(2)).toStartWith("thread 7 ");

    await open(2);
    await data.nth(6).waitFor();
    expect(await text(3)).toStartWith("java.lang.Thread 4 ");
    await open(3);
    await data.nth(10).waitFor();
    // An object row says its address and its kinds of root.
    const [, , address] = cliRows(["--expand", "3,1", "gc_roots"])[0]!.match(/^(\s*)(0x[0-9A-F]+)/)!;
    expect(await text(4)).toContain(address!);
    expect(await text(4)).toContain("thread");
    await open(4);
    await data.nth(11).waitFor();
    expect(await text(5)).toContain("<class>");
    // Only object rows have a retained size, and nothing offers to calculate one.
    expect(await page.locator("tbody .wb-calculate").count()).toBe(0);
    expect(await text(3)).toBe("java.lang.Thread 4 416 B");
    if (ROOTS_SCREENSHOT) await page.screenshot({ path: resolve(ROOTS_SCREENSHOT) });
    await page.emulateMedia({ colorScheme: "light" });
    if (ROOTS_SCREENSHOT) await page.screenshot({ path: resolve(ROOTS_SCREENSHOT.replace(/\.png$/, "-light.png")) });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
  }
}, 120_000);

test("the selected rows are copied by address, class, value, query and as shown, and a value is saved", async () => {
  const { MNEMOSYNE_CLI, COPY_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const url = new URL(new TextDecoder().decode(first.value).trim());
    const context = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      colorScheme: "dark",
      permissions: ["clipboard-read", "clipboard-write"],
      acceptDownloads: true,
    });
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(url.href);
    await inWorkbench(page);
    await openHistogram(page);
    const status = page.getByRole("contentinfo");
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    const data = page.locator("tbody tr[aria-selected]");
    const row = (name: string) => data.filter({ has: page.getByTitle(name, { exact: true }) });
    const menu = page.getByRole("menu", { name: "Queries for the selected rows" });
    const choices = page.getByRole("menu", { name: "Copy" });
    const item = (name: string) => choices.getByRole("menuitem", { name: new RegExp(`^${name}`) });
    const clipboard = () => page.evaluate(() => navigator.clipboard.readText());
    const open = async (target: ReturnType<typeof row>) => {
      await target.click({ button: "right" });
      await menu.getByRole("menuitem", { name: "Copy" }).click();
      await choices.waitFor();
    };
    const copy = async (target: ReturnType<typeof row>, name: string) => {
      await page.evaluate(() => navigator.clipboard.writeText(""));
      await open(target);
      await item(name).click();
      await page.waitForFunction(async () => (await navigator.clipboard.readText()) !== "");
      return clipboard();
    };
    const save = async (target: ReturnType<typeof row>) => {
      await open(target);
      const [download] = await Promise.all([page.waitForEvent("download"), item("Save value to file").click()]);
      return { name: download.suggestedFilename(), bytes: readFileSync(await download.path()) };
    };

    // A class row: its name, its class object's address, a query of its instances.
    const strings = row("java.lang.String");
    expect(await copy(strings, "Class name")).toBe("java.lang.String");
    expect(await copy(strings, "Address")).toMatch(/^0x[0-9A-F]{8}$/);
    expect(await copy(strings, "OQL query")).toBe('SELECT * FROM "java.lang.String";');
    const shown = (await copy(strings, "Selection")).split("\n");
    expect(shown.length).toBe(2);
    expect(shown[1]!.split("\t")[0]).toBe("java.lang.String");
    // Two classes are one query, which selects the objects of both.
    await strings.click();
    await row("java.lang.Integer").click({ modifiers: ["Control"] });
    const both = await copy(strings, "OQL query");
    expect(both).toContain('"java.lang.Integer"');
    expect(cliRows(["list_objects", both]).length).toBe(8238 + 1306);
    expect(await copy(strings, "Class name")).toBe("java.lang.String\njava.lang.Integer");

    // P2-23 acceptance: the value of the strings that read "main".
    const select = 'SELECT * FROM "java.lang.String" WHERE @toString = "main";';
    const mains = cliRows(["object_values", select]).map((line) => line.split(" | ")[0]!);
    expect(mains.length).toBe(3);
    await runQuery(page, `list_objects ${select}`);
    await status.getByText("3 of 3 rows").waitFor({ timeout: 30_000 });
    expect(await copy(data.first(), "Value")).toBe("main");
    const address = await copy(data.first(), "Address");
    expect(mains).toContain(address);
    expect(await copy(data.first(), "OQL query")).toContain("@objectId = ");
    await data.first().click();
    await data.last().click({ modifiers: ["Shift"] });
    expect(await copy(data.first(), "Value")).toBe("main\nmain\nmain");
    await open(data.first());
    if (COPY_SCREENSHOT) await page.screenshot({ path: resolve(COPY_SCREENSHOT) });
    await page.keyboard.press("Escape");
    await data.first().click();
    const text = await save(data.first());
    expect([text.name, text.bytes.toString("utf8")]).toEqual(["value.txt", "main"]);

    // A string's array is saved as its bytes, as long as the array.
    await data.first().getByRole("button", { name: "Open row" }).click();
    const array = data.filter({ has: page.getByTitle("byte[]", { exact: true }) });
    await array.click();
    const binary = await save(array);
    expect([binary.name, binary.bytes.toString("latin1")]).toEqual(["value.bin", "main"]);

    // Copy selection is the rows as shown: in their order, with the share column,
    // also for rows of a range that were never in view.
    const copied = async () => {
      await page.evaluate(() => navigator.clipboard.writeText(""));
      await page.keyboard.press("Control+c");
      await page.waitForFunction(async () => (await navigator.clipboard.readText()) !== "");
      return (await clipboard()).split("\n").map((line) => line.split("\t"));
    };
    const scroll = page.getByRole("group", { name: "Result rows" });
    const end = async () => {
      await scroll.evaluate((element) => (element.scrollTop = element.scrollHeight));
      await data.and(page.locator(":not(.wb-loading)")).last().waitFor();
      await page.waitForTimeout(500);
    };
    const name = (line: number) => data.nth(line).locator(".wb-class").getAttribute("title");
    await page.getByRole("tab", { name: /^Histogram/ }).first().click();
    await status.getByText("863 of 863 rows").waitFor({ timeout: 30_000 });
    await scroll.evaluate((element) => (element.scrollTop = 0));
    const top = await name(0);
    await data.first().click();
    await end();
    const bottom = await data.last().locator(".wb-class").getAttribute("title");
    await data.last().click({ modifiers: ["Shift"] });
    await status.getByText("863 selected").waitFor({ timeout: 30_000 });
    let lines = await copied();
    expect(lines.length).toBe(864);
    expect(lines[0]!.at(-1)).toBe("Share of heap");
    expect([lines[1]![0], lines.at(-1)![0]]).toEqual([top!, bottom!]);
    const shares = lines.slice(1).map((line) => parseFloat(line.at(-1)!));
    expect(shares).toEqual([...shares].sort((a, b) => b - a));
    // Sorted anew, the same rows are copied in the new order.
    await page.getByRole("columnheader", { name: /^Class/ }).getByRole("button").first().click();
    await page.getByRole("columnheader", { name: /^Class/ }).and(page.locator("[aria-sort]")).waitFor();
    await page.waitForTimeout(500);
    const head = [await name(0), await name(1), await name(2)];
    await end();
    const last = await data.last().locator(".wb-class").getAttribute("title");
    await scroll.focus();
    lines = await copied();
    expect(lines.length).toBe(864);
    expect(lines.slice(1, 4).map((line) => line[0])).toEqual(head as string[]);
    expect(lines.at(-1)![0]).toBe(last!);

    // Rows of references keep their field names, values and root kinds.
    await runQuery(page, `list_objects ${select}`);
    await data.first().click({ button: "right" });
    await menu.getByRole("menuitem", { name: "List objects: outgoing references" }).click();
    const pane = (side: string) => page.getByRole("region", { name: side });
    for (const side of ["Outgoing", "Incoming"]) {
      const rows = pane(side).locator("tbody tr[aria-selected]");
      await rows.first().waitFor({ timeout: 30_000 });
      await rows.nth(1).waitFor();
      // A string's first reference is its class, its second the array.
      const row = rows.nth(side === "Outgoing" ? 2 : 1);
      await row.click();
      // The menu copies the rows of the pane in use.
      const text = await copy(row, "Selection");
      const [header, line, ...more] = text.split("\n");
      expect(more).toEqual([]);
      expect(header!.split("\t")[0]).toBe("Object");
      const shownText = await row.locator(".wb-object > *").allInnerTexts();
      expect(shownText.length).toBeGreaterThan(2);
      expect(line!.split("\t")[0]!.replaceAll(".", "")).toContain(shownText[0]!.replaceAll(".", ""));
      expect(line!.split("\t")[0]).toContain("@ 0x");
      if (side === "Outgoing") expect(line!.split("\t")[0]).toMatch(/^value byte\[\] @ 0x/);
    }

    // Entries that cannot work say why.
    await runQuery(page, "histogram -by_package");
    await data.filter({ hasText: "java" }).first().waitFor({ timeout: 30_000 });
    await open(data.filter({ hasText: "java" }).first());
    expect(await item("Address").isDisabled()).toBe(true);
    expect(await item("Address").getAttribute("title")).toBe("A selected row stands for no one object");
    expect(await item("Class name").isDisabled()).toBe(true);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 180_000);

test("a file of several heaps says which one is open, and another is chosen", async () => {
  const { MNEMOSYNE_CLI, TWO_HEAPS, HEAPS_SCREENSHOT } = process.env;
  if (!DUMP || !TWO_HEAPS || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) {
    throw new Error("set DUMP, TWO_HEAPS, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  }
  // The objects of each heap, as the CLI counts them.
  const [first, second] = ["1", "2"].map((number) => {
    const out = Bun.spawnSync([resolve(MNEMOSYNE_CLI), "--heap-number", number, "run", resolve(TWO_HEAPS), "heap_dump_overview"]);
    expect(out.exitCode).toBe(0);
    const row = out.stdout.toString().split("\n").find((line) => line.includes(" | "))!;
    return `${count(Number(row.split(" | ")[1]))} objects`;
  });
  expect(first).not.toBe(second);

  const browser = await chromium.launch({ channel: "chrome" });
  const open = async (dump: string) => {
    const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(dump), "--ui", resolve(import.meta.dir, "../dist")], {
      stdout: "pipe",
      stderr: "inherit",
    });
    const line = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(line.value).trim());
    await inWorkbench(page);
    await page.getByRole("table", { name: "Biggest objects by retained size" }).waitFor({ timeout: 60_000 });
    return { server, page, errors };
  };
  let server: ReturnType<typeof Bun.spawn> | undefined;
  try {
    const two = await open(TWO_HEAPS);
    server = two.server;
    const { page, errors } = two;
    const header = page.locator(".wb header");
    const chooser = header.getByRole("button", { name: /^Heap \d+ of \d+$/ });
    expect(await chooser.innerText()).toContain("Heap 1 of 2");
    expect(await header.innerText()).toContain(first);
    // The header says which heap; the command line's way to choose has no place here.
    expect(await page.locator(".wb").innerText()).not.toContain("--heap-number");

    // A class that only the second heap has objects of.
    const late = async () => {
      await page.keyboard.press("Control+k");
      await page.getByRole("combobox").fill("histogram");
      await page.keyboard.press("Enter");
      const filter = page.locator(".wb-class-filter input");
      await filter.fill("TwoHeaps\\$Late");
      await filter.press("Enter");
      await page.locator("footer", { hasText: /\d of \d+ rows/ }).waitFor();
      return page.locator(".wb-table tbody").innerText();
    };

    await chooser.click();
    const menu = page.getByRole("menu", { name: "Heaps of this file" });
    expect(await menu.getByRole("menuitem").allInnerTexts()).toEqual(["Heap 1 (open)", "Heap 2"]);
    if (HEAPS_SCREENSHOT) await page.screenshot({ path: HEAPS_SCREENSHOT });
    // From the keyboard.
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await header.getByRole("button", { name: "Heap 2 of 2" }).waitFor({ timeout: 60_000 });
    await header.getByText(second).waitFor({ timeout: 60_000 });
    if (HEAPS_SCREENSHOT) {
      await page.getByRole("table", { name: "Biggest objects by retained size" }).waitFor();
      await page.screenshot({ path: HEAPS_SCREENSHOT.replace(/\.png$/, "-second.png") });
    }
    expect(await late()).toContain("700");

    await chooser.click();
    await menu.getByRole("menuitem", { name: "Heap 1" }).click();
    await header.getByRole("button", { name: "Heap 1 of 2" }).waitFor({ timeout: 60_000 });
    await header.getByText(first).waitFor({ timeout: 60_000 });
    expect(errors).toEqual([]);
    server.kill();

    // A file of one heap has nothing to choose.
    const one = await open(DUMP);
    server = one.server;
    expect(await one.page.locator(".wb header").getByRole("button", { name: /^Heap/ }).count()).toBe(0);
    expect(one.errors).toEqual([]);
  } finally {
    await browser.close();
    server?.kill();
  }
}, 180_000);

test("a long sort is said in the footer and is cancelled there", async () => {
  const { SORT_SCREENSHOT } = process.env;
  if (!BIG || !MNEMOSYNE_WEB) throw new Error("set BIG and MNEMOSYNE_WEB");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(BIG), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page, 120_000);
    await openHistogram(page);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });
    // Every instance of the class with the most of them.
    await page.getByRole("button", { name: /^Objects/ }).click();
    await page.locator('th[aria-sort="descending"][data-column="objects"]').waitFor({ timeout: 30_000 });
    await rows.first().click({ button: "right" });
    await page.getByRole("menuitem", { name: /^List objects: outgoing/ }).click();
    const running = page.locator(".wb-running");
    await page.getByRole("tab", { name: /^List objects/, selected: true }).waitFor();
    await running.waitFor({ state: "detached", timeout: 60_000 });
    await rows.first().waitFor({ timeout: 60_000 });
    const before = await rows.first().innerText();

    const header = page.locator('th[data-column="class"] .wb-head > button');
    await header.click();
    await running.getByText("Sorting").waitFor();
    if (SORT_SCREENSHOT) await page.screenshot({ path: resolve(SORT_SCREENSHOT) });
    const clicked = performance.now();
    await running.getByRole("button", { name: "Cancel" }).click();
    await running.waitFor({ state: "detached" });
    expect(performance.now() - clicked).toBeLessThan(1500);
    // The rows stay as they were, and nothing says they are sorted.
    expect(await rows.first().innerText()).toBe(before);
    expect(await page.locator('th[data-column="class"]').getAttribute("aria-sort")).toBeNull();
    // The host is free again: the same sort, let run to its end.
    await header.click();
    await page.locator('th[data-column="class"][aria-sort]').waitFor({ timeout: 60_000 });
    await running.waitFor({ state: "detached" });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 240_000);

test("objects are named beside class and address, as the CLI names them", async () => {
  const { MNEMOSYNE_CLI, NAMES_SCREENSHOT } = process.env;
  if (!DUMP || !MNEMOSYNE_WEB || !MNEMOSYNE_CLI) throw new Error("set DUMP, MNEMOSYNE_WEB and MNEMOSYNE_CLI");
  const server = Bun.spawn([resolve(MNEMOSYNE_WEB), resolve(DUMP), "--ui", resolve(import.meta.dir, "../dist")], {
    stdout: "pipe",
    stderr: "inherit",
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const first = await server.stdout.getReader().read();
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new TextDecoder().decode(first.value).trim());
    await inWorkbench(page);

    // Every thread, each with the name `run` gives it, the last cell.
    const query = "list_objects java.lang.Thread -include_subclasses";
    const threads = cliRows(["list_objects", "java.lang.Thread", "-include_subclasses"], true).map((line) => line.split(" | "));
    expect(threads.map((cells) => cells.at(-1))).toContain("main");
    await runQuery(page, query);
    const rows = page.locator("tbody tr[aria-selected]");
    await rows.first().waitFor({ timeout: 60_000 });
    expect(await rows.count()).toBe(threads.length);
    for (const [at, cells] of threads.entries()) {
      expect(await rows.nth(at).innerText()).toContain(`"${cells.at(-1)}"`);
    }
    // The inspector names the selected object too.
    await rows.first().click();
    const inspector = page.getByRole("complementary", { name: "Inspector" });
    await inspector.getByRole("heading", { name: `"${threads[0]!.at(-1)}"` }).waitFor();
    if (NAMES_SCREENSHOT) await page.screenshot({ path: resolve(NAMES_SCREENSHOT) });
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);
