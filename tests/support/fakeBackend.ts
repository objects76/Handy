import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";

export type Call = [command: string, args: Record<string, unknown>];

/** What the real app answered, recorded by tests/app/commands.ts. */
const recorded = (): Record<string, unknown> => {
  const outcomes = JSON.parse(
    readFileSync(join(import.meta.dirname, "../app/commands.expected.json"), {
      encoding: "utf8",
    }),
  ) as { command: string; ok?: unknown }[];
  const answers: Record<string, unknown> = {};
  for (const { command, ok } of outcomes) {
    if (ok !== undefined) answers[command] ??= ok;
  }
  return answers;
};

const DEVICES = ["Default", "Webcam", "Headset"].map((name, i) => ({
  index: i === 0 ? "default" : String(i),
  name,
  is_default: i === 0,
}));

/** Answers that depend on the machine, so they are not recorded. */
const FIXED = {
  get_available_microphones: DEVICES,
  get_available_output_devices: DEVICES,
  get_microphone_channels: 2,
  get_available_typing_tools: ["auto", "xdotool", "wtype"],
  get_available_accelerators: {
    transcribe: ["auto", "cpu", "gpu"],
    gpu_devices: [],
  },
  is_update_checks_locked: false,
  is_laptop: true,
  get_active_notices: [],
};

/**
 * Loads the page with a stand-in for the Rust side. Commands get recorded
 * answers, or null when there is none, and are logged for `takeCalls`.
 */
export const useFakeBackend = async (
  page: Page,
  settings: Record<string, unknown> = {},
  answers: Record<string, unknown> = {},
) => {
  const all = { ...recorded(), ...FIXED, ...answers };
  const defaults = all.get_default_settings as Record<string, unknown>;
  all.get_app_settings = {
    ...defaults,
    onboarding_completed: true,
    show_whats_new_on_update: false,
    ...settings,
  };

  await page.addInitScript((answers) => {
    const calls: [string, unknown][] = [];
    let nextId = 1;
    Object.assign(window, {
      __calls: calls,
      __TAURI_OS_PLUGIN_INTERNALS__: {
        platform: "linux",
        os_type: "linux",
        family: "unix",
        arch: "x86_64",
        version: "22.4.0",
        eol: "\n",
        exe_extension: "",
      },
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      __TAURI_INTERNALS__: {
        metadata: {
          currentWindow: { label: "main" },
          currentWebview: { windowLabel: "main", label: "main" },
        },
        plugins: { path: { sep: "/", delimiter: ":" } },
        convertFileSrc: (path: string) => `asset://${path}`,
        transformCallback: () => nextId++,
        unregisterCallback: () => {},
        invoke: async (command: string, args: unknown = {}) => {
          if (command === "plugin:event|listen") return nextId++;
          if (command === "plugin:app|version") return "0.0.0-test";
          if (!command.startsWith("plugin:")) calls.push([command, args]);
          return structuredClone(answers[command] ?? null);
        },
      },
    });
  }, all);
  await page.goto("/");
};

/** The commands sent since the last call. */
export const takeCalls = (page: Page): Promise<Call[]> =>
  page.evaluate(() =>
    (window as unknown as { __calls: Call[] }).__calls.splice(0),
  );
