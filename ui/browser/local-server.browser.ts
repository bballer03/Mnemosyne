/**
 * The built UI in a real browser against `mnemosyne-web` on a real dump.
 *
 *   bun run build
 *   cargo build --manifest-path ../tauri/session-ops/Cargo.toml --bin mnemosyne-web
 *   DUMP=heap.hprof OBJECTS=54,059 MNEMOSYNE_WEB=path/to/mnemosyne-web bun run test:browser
 *
 * Needs Google Chrome. SCREENSHOT=file.png keeps a picture of the dashboard.
 *
 * The second test needs no server: ARTIFACT is `analyze --format json` output
 * and DOMINATORS its line, for example "12 of 9515". ARTIFACT_SCREENSHOT keeps
 * a picture of the dominator page.
 */
import { expect, test } from "bun:test";
import { networkInterfaces } from "node:os";
import { resolve } from "node:path";
import { connect } from "node:net";
import { request } from "node:http";
import { chromium } from "playwright-core";

const { DUMP, OBJECTS, MNEMOSYNE_WEB, SCREENSHOT } = process.env;
const { ARTIFACT, DOMINATORS, ARTIFACT_SCREENSHOT } = process.env;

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
    await page.waitForURL("**/dashboard**", { timeout: 60_000 });
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });
    if (SCREENSHOT) {
      await page.screenshot({ path: resolve(SCREENSHOT), fullPage: true });
    }
    // A query runs on the loaded dump.
    await page.getByText("OQL Lab").click();
    await page.getByRole("button", { name: "Run Query" }).click();
    await page.getByRole("button", { name: /^Inspect object 0x/ }).first().waitFor();

    // The token outlives the router dropping it from the address.
    await page.goto(url.origin);
    await page.waitForURL("**/dashboard**", { timeout: 60_000 });
    await page.getByText(OBJECTS).first().waitFor({ timeout: 30_000 });
    expect(commands.filter((command) => command === "run_desktop_analysis")).toHaveLength(2);
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
  }
}, 120_000);

test("the dominator page of an artifact says how many top-level dominators the heap has", async () => {
  if (!ARTIFACT || !DOMINATORS) {
    throw new Error("set ARTIFACT and DOMINATORS");
  }
  const dist = resolve(import.meta.dir, "../dist");
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(incoming) {
      const file = Bun.file(dist + new URL(incoming.url).pathname);
      return new Response((await file.exists()) ? file : Bun.file(`${dist}/index.html`));
    },
  });
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    await page.goto(server.url.href);
    await page.locator('input[type="file"]').setInputFiles(resolve(ARTIFACT));
    await page.waitForURL("**/dashboard**", { timeout: 30_000 });
    await page.getByRole("link", { name: "Heap Explorer" }).first().click();
    const count = page.getByText(`This artifact holds ${DOMINATORS} top-level dominators.`);
    await count.waitFor();
    if (ARTIFACT_SCREENSHOT) {
      await count.scrollIntoViewIfNeeded();
      await page.screenshot({ path: resolve(ARTIFACT_SCREENSHOT) });
    }
  } finally {
    await browser.close();
    server.stop(true);
  }
}, 60_000);
