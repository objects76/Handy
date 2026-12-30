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
 * answers, or null when there is none, and are logged for `takeCalls`. The
 * answer `{ $error }` makes the command fail.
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
  all.get_custom_words = answers.get_custom_words ?? settings.custom_words;

  await page.addInitScript((answers) => {
    const calls: [string, unknown][] = [];
    let nextId = 1;
    const callbacks = new Map<number, (event: unknown) => void>();
    const listeners: [event: string, callback: number][] = [];
    Object.assign(window, {
      __calls: calls,
      __answers: answers,
      __emit: (event: string, payload: unknown) => {
        for (const [name, callback] of listeners) {
          if (name === event) callbacks.get(callback)?.({ event, payload });
        }
      },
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
        transformCallback: (callback: (event: unknown) => void) => {
          callbacks.set(nextId, callback);
          return nextId++;
        },
        unregisterCallback: () => {},
        invoke: async (command: string, args: unknown = {}) => {
          if (command === "plugin:event|listen") {
            const { event, handler } = args as {
              event: string;
              handler: number;
            };
            listeners.push([event, handler]);
            return nextId++;
          }
          if (command === "plugin:app|version") return "0.0.0-test";
          if (!command.startsWith("plugin:")) calls.push([command, args]);
          const answer = answers[command] ?? null;
          if (answer instanceof Object && "$error" in answer) {
            throw answer.$error;
          }
          return structuredClone(answer);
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

/** Changes what a command answers from now on. */
export const answer = (page: Page, command: string, value: unknown) =>
  page.evaluate(
    ([command, value]) => {
      (window as unknown as { __answers: Record<string, unknown> }).__answers[
        command as string
      ] = value;
    },
    [command, value],
  );

/** Tells the page what the backend would, such as `tauri://focus`. */
export const emit = (page: Page, event: string, payload: unknown = null) =>
  page.evaluate(
    ([event, payload]) =>
      (
        window as unknown as { __emit: (e: unknown, p: unknown) => void }
      ).__emit(event, payload),
    [event, payload],
  );
