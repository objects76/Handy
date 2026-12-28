/**
 * Runs the real app and checks what every settings command does.
 *
 * Each case in commands.cases.json is sent to the backend the way the settings
 * window sends it. The reply, the settings that changed and the events emitted
 * are compared with commands.expected.json, so a refactoring that changes any
 * of them shows up as a diff.
 *
 * Linux only. Needs a debug build, Xvfb, dbus and WebKitWebDriver
 * (`webkit2gtk-driver`). The app runs in a temporary home, so your own settings
 * are not touched.
 *
 *   cargo build --manifest-path src-tauri/Cargo.toml
 *   bun run test:commands            # compare
 *   bun run test:commands --update   # accept the current behavior
 */
import { spawn, type ChildProcess } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type Settings = Record<string, Json>;
type Case = [command: string, args?: Record<string, Json>];
interface Outcome {
  command: string;
  args: Record<string, Json>;
  ok?: Json;
  error?: Json;
  changed: Settings;
  events: Json[];
}

const root = resolve(import.meta.dir, "../..");
const CASES = join(import.meta.dir, "commands.cases.json");
const EXPECTED = join(import.meta.dir, "commands.expected.json");
const binary =
  process.env.HANDY_BIN ?? join(root, "src-tauri/target/debug/handy");
const DRIVER_PORT = Number(process.env.HANDY_TEST_DRIVER_PORT ?? 4455);
const DRIVER = `http://127.0.0.1:${DRIVER_PORT}`;
const DEV_SERVER = "http://localhost:1420";
const EVENTS = ["settings-changed", "theme-changed"];

/** One spelling per value: Rust's maps come in a different order each time. */
const canonical = (value: unknown, indent?: number) =>
  JSON.stringify(
    value,
    (_, v) =>
      v && typeof v === "object" && !Array.isArray(v)
        ? Object.fromEntries(
            Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1)),
          )
        : v,
    indent,
  );

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

const until = async <T>(
  what: string,
  check: () => Promise<T | undefined | false>,
  timeoutMs = 60_000,
): Promise<T> => {
  const deadline = Date.now() + timeoutMs;
  let last: unknown;
  while (Date.now() < deadline) {
    try {
      const value = await check();
      if (value) return value;
    } catch (error) {
      last = error;
    }
    await sleep(200);
  }
  throw new Error(`Timed out waiting for ${what}: ${last ?? "no answer"}`);
};

const responds = (url: string) => async () => {
  const response = await fetch(url);
  await response.arrayBuffer();
  return true as const;
};

const driver = async (path: string, body?: unknown, method = "POST") => {
  const response = await fetch(`${DRIVER}${path}`, {
    method,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const { value } = (await response.json()) as { value: any };
  if (!response.ok) throw new Error(`${path}: ${JSON.stringify(value)}`);
  return value;
};

const main = async () => {
  if (!existsSync(binary)) throw new Error(`Build the app first: ${binary}`);

  const home = mkdtempSync(join(tmpdir(), "handy-commands-"));
  const runtime = join(home, "run");
  mkdirSync(runtime, { mode: 0o700 });
  const env = {
    ...process.env,
    HOME: home,
    XDG_DATA_HOME: join(home, "data"),
    XDG_CONFIG_HOME: join(home, "config"),
    XDG_CACHE_HOME: join(home, "cache"),
    XDG_RUNTIME_DIR: runtime,
    LANG: "en_US.UTF-8",
    LANGUAGE: "en_US",
    WAYLAND_DISPLAY: undefined,
    // Staged there by the build; `cargo run` would find them on its own.
    LD_LIBRARY_PATH: join(root, "src-tauri/transcribe-libs"),
    HANDY_DISABLE_UPDATER: "1",
    TAURI_AUTOMATION: "true",
    TAURI_WEBVIEW_AUTOMATION: "true",
  };
  const children: ChildProcess[] = [];
  const start = (command: string, args: string[], cwd = root) => {
    const child = spawn(command, args, {
      cwd,
      env,
      detached: true,
      stdio: process.env.HANDY_TEST_VERBOSE ? "inherit" : "ignore",
    });
    child.on("error", (error) => console.error(`${command}: ${error.message}`));
    children.push(child);
  };

  let session: string | undefined;
  try {
    const devServerRunning = await responds(DEV_SERVER)().catch(() => false);
    if (!devServerRunning) start("bunx", ["vite", "--strictPort"]);
    // The app exports src/bindings.ts relative to its working directory.
    start(
      "xvfb-run",
      [
        "-a",
        "dbus-run-session",
        "--",
        "WebKitWebDriver",
        `--port=${DRIVER_PORT}`,
      ],
      join(root, "src-tauri"),
    );
    await until("the dev server", responds(DEV_SERVER));
    await until("WebKitWebDriver", responds(`${DRIVER}/status`));

    const created = await driver("/session", {
      capabilities: {
        alwaysMatch: { "webkitgtk:browserOptions": { binary, args: [] } },
      },
    });
    session = created.sessionId as string;
    const base = `/session/${session}`;
    await driver(`${base}/timeouts`, { script: 60_000 });

    const run = (script: string, ...args: unknown[]) =>
      driver(`${base}/execute/async`, { script, args });
    const invoke = async (command: string, args: Record<string, Json> = {}) =>
      (await run(
        `const [command, args, done] = arguments;
         window.__TAURI_INTERNALS__.invoke(command, args).then(
           (ok) => done({ ok: ok ?? null }),
           (error) => done({ error: error instanceof Error ? error.message : error }));`,
        command,
        args,
      )) as { ok?: Json; error?: Json };
    const readSettings = async () =>
      (await invoke("get_app_settings")).ok as Settings;

    await until("the app window", async () =>
      Boolean((await invoke("get_app_settings")).ok),
    );
    await invoke("complete_onboarding");
    await invoke("initialize_shortcuts");
    await run(
      `const [names, done] = arguments;
       const tauri = window.__TAURI_INTERNALS__;
       window.__seen = [];
       Promise.all(names.map((event) => tauri.invoke("plugin:event|listen", {
         event,
         target: { kind: "Any" },
         handler: tauri.transformCallback((e) => window.__seen.push([event, e.payload])),
       }))).then(() => done(), (error) => done(String(error)));`,
      EVENTS,
    );

    const cases = JSON.parse(readFileSync(CASES, "utf8")) as Case[];
    const outcomes: Outcome[] = [];
    let before = await readSettings();
    for (const [command, rawArgs = {}] of cases) {
      // Prompt ids hold the time they were made, so name the newest one.
      const newest = (before.post_process_prompts as { id: string }[]).at(-1);
      const args = JSON.parse(
        JSON.stringify(rawArgs).replaceAll("$newestPrompt", newest?.id ?? ""),
      ) as Record<string, Json>;
      const reply = await invoke(command, args);
      const after = await readSettings();
      const changed = Object.fromEntries(
        Object.entries(after).filter(
          ([key, value]) => canonical(value) !== canonical(before[key]),
        ),
      );
      const events = (await run(
        `const done = arguments[0]; setTimeout(() => done(window.__seen.splice(0)), 30);`,
      )) as Json[];
      outcomes.push({ command, args: rawArgs, ...reply, changed, events });
      before = after;
    }

    const actual = stringify(outcomes, home);
    if (process.argv.includes("--update")) {
      writeFileSync(EXPECTED, actual);
      console.log(`Saved ${outcomes.length} outcomes`);
      return;
    }
    const differences = compare(readFileSync(EXPECTED, "utf8"), actual);
    if (differences.length > 0) {
      console.error(differences.join("\n"));
      throw new Error(`${differences.length} of ${cases.length} cases changed`);
    }
    console.log(`${cases.length} command cases behave as expected`);
  } finally {
    if (session)
      await driver(`/session/${session}`, undefined, "DELETE").catch(() => {});
    for (const child of children) {
      try {
        process.kill(-child.pid!, "SIGTERM");
      } catch {
        // Already gone.
      }
    }
    await sleep(500);
    rmSync(home, { recursive: true, force: true });
  }
};

/** Without the parts that differ on every run. */
const stringify = (outcomes: Outcome[], home: string) =>
  `${canonical(outcomes, 2)
    .replaceAll(home, "<home>")
    .replace(/prompt_\d{13}/g, "prompt_<time>")}\n`;

const compare = (expected: string, actual: string): string[] => {
  const [want, got] = [expected, actual].map(
    (text) => JSON.parse(text) as Outcome[],
  );
  return Array.from({ length: Math.max(want.length, got.length) }, (_, i) => {
    const [a, b] = [want[i], got[i]].map((o) => JSON.stringify(o, null, 2));
    return a === b ? "" : `#${i}\n- expected ${a}\n+ actual ${b}`;
  }).filter(Boolean);
};

await main();
