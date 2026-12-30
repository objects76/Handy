import { expect, test, type Locator, type Page } from "@playwright/test";
import { takeCalls, useFakeBackend, type Call } from "./support/fakeBackend";

/**
 * Pins what the settings window shows and which commands its controls send, so
 * a refactoring can be checked against the behavior before it. Accept an
 * intended change with `bunx playwright test --update-snapshots`.
 */
const SECTIONS = {
  general: { en: "General", ko: "일반" },
  history: { en: "History", ko: "히스토리" },
  models: { en: "Models", ko: "모델" },
  advanced: { en: "Advanced", ko: "고급" },
  postprocessing: { en: "Post Process", ko: "후처리" },
  debug: { en: "Debug", ko: "디버그" },
  about: { en: "About", ko: "정보" },
} as const;
type Section = keyof typeof SECTIONS;

/** Turns on every section and every control that hides behind a setting. */
const EVERYTHING = {
  debug_mode: true,
  experimental_enabled: true,
  post_process_enabled: true,
  audio_feedback: true,
  chinese_script: "traditional_tw",
  spoken_languages: ["ko", "zh"],
  custom_words: ["Handy", "Docker = 도커"],
  history_limit: 7,
};

const HISTORY = {
  entries: [
    {
      id: 1,
      file_name: "handy-1.wav",
      timestamp: 1700000000,
      saved: true,
      title: "First",
      transcription_text: "안녕하세요. 회의는 3시입니다.",
      raw_text: "안녕하세요. 음 회의는 세 시입니다.",
      post_processed_text: null,
      post_process_prompt: null,
      post_process_requested: false,
    },
  ],
  has_more: false,
};

const openSection = async (
  page: Page,
  section: Section,
  language: "en" | "ko",
  answers: Record<string, unknown> = {},
) => {
  await useFakeBackend(
    page,
    { ...EVERYTHING, app_language: language },
    { get_history_entries: HISTORY, ...answers },
  );
  await sidebarEntry(page, SECTIONS[section][language]).click();
  await page.waitForLoadState("networkidle");
  return page.locator(".overflow-y-auto").first();
};

const sidebarEntry = (page: Page, name: string) =>
  page.locator("p.truncate", { hasText: new RegExp(`^${name}$`) });

const describe = ([command, args]: Call) =>
  `${command} ${JSON.stringify(args)}`;

/** Commands that report on the page instead of changing something. */
const isRead = ([command]: Call) => /^(get|is|check|run)_/.test(command);

const sent = async (page: Page) => {
  await page.waitForTimeout(50);
  return (await takeCalls(page)).filter((call) => !isRead(call)).map(describe);
};

const each = async (all: Locator, act: (one: Locator) => Promise<void>) => {
  const count = await all.count();
  for (let i = 0; i < count; i++) {
    const one = all.nth(i);
    if (await one.isEnabled()) await act(one);
  }
};

test.use({ locale: "en-US", timezoneId: "Asia/Seoul" });

test.beforeEach(async ({ page }) => {
  await page.clock.setFixedTime(new Date("2026-12-29T00:00:00Z"));
});

for (const section of Object.keys(SECTIONS) as Section[]) {
  for (const language of ["en", "ko"] as const) {
    test(`${section} shows the same content (${language})`, async ({
      page,
    }) => {
      const content = await openSection(page, section, language);
      const shown = [await content.ariaSnapshot(), "", "Explanations:"];
      await each(content.locator("button.cursor-help"), async (info) => {
        await info.scrollIntoViewIfNeeded();
        // Scrolling closes explanations, so let it settle first.
        await page.waitForTimeout(50);
        await info.dispatchEvent("pointerdown");
        shown.push(await page.getByRole("tooltip").innerText());
        await info.press("Escape");
      });
      expect(shown.join("\n")).toMatchSnapshot(`${section}-${language}.txt`);
    });
  }

  test(`${section} controls send the same commands`, async ({ page }) => {
    const content = await openSection(page, section, "en");
    await sent(page);
    const log: string[] = [];
    const onboardingPreview = page.getByText("Exit Preview");
    const record = async (label: string) => {
      log.push(`${label}: ${(await sent(page)).join(" | ") || "nothing"}`);
    };

    await each(content.getByRole("checkbox"), async (toggle) => {
      const name = await toggle.getAttribute("aria-label");
      // On and back off again, so later controls see the same page.
      for (let i = 0; i < 2; i++) {
        await toggle.press("Space");
        await record(`switch ${name}`);
      }
    });

    await each(content.getByRole("slider"), async (slider) => {
      await slider.press("ArrowRight");
      await record(`slider ${await slider.getAttribute("aria-label")}`);
    });

    await each(
      content.locator("button[aria-expanded].grid"),
      async (dropdown) => {
        const before = (await dropdown.innerText()).trim();
        const options = dropdown.locator("xpath=following-sibling::div/button");
        await dropdown.click();
        const labels = await options.allInnerTexts();
        await page.keyboard.press("Escape");
        for (let i = 0; i < labels.length; i++) {
          await dropdown.click();
          const option = options.nth(i);
          if (await option.isEnabled()) {
            await option.click();
            await record(`dropdown ${before} -> ${labels[i].split("\n")[0]}`);
            if (await onboardingPreview.isVisible()) {
              await onboardingPreview.click();
              await sent(page);
            }
          } else {
            await page.keyboard.press("Escape");
          }
        }
      },
    );

    expect(log.join("\n")).toMatchSnapshot(`${section}-commands.txt`);
  });
}

test("custom words can be edited as text", async ({ page }) => {
  await openSection(page, "advanced", "en");
  await sent(page);
  const open = page.getByRole("button", { name: "Edit as Text" });
  const dialog = page.getByRole("dialog");
  const text = dialog.getByRole("textbox");
  const save = dialog.getByRole("button", { name: "Save" });

  await open.click();
  await expect(text).toHaveValue("Handy\nDocker = 도커");
  await expect(save).toBeDisabled();

  await text.fill(`Handy\n${"a".repeat(101)}`);
  await expect(dialog.getByRole("alert")).toContainText("Line 2");
  await expect(save).toBeDisabled();
  // Escape keeps unsaved text.
  await text.press("Escape");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(dialog).toBeHidden();
  expect(await sent(page)).toEqual([]);

  await open.click();
  await text.fill("Handy\n\nDocker = 도커, 다커\nJira = 지라\nJira = 지라\n");
  await save.click();
  await expect(dialog).toBeHidden();
  expect(await sent(page)).toEqual([
    'update_custom_words {"words":["Handy","Docker = 도커, 다커","Jira = 지라"]}',
  ]);
  await expect(page.getByTitle("Edit Jira = 지라")).toBeVisible();

  await open.click();
  await text.press("Escape");
  await expect(dialog).toBeHidden();
});

test("a word removed as text doesn't come back from the input box", async ({
  page,
}) => {
  await openSection(page, "advanced", "en");
  const input = page.getByPlaceholder("Add a word");
  const open = page.getByRole("button", { name: "Edit as Text" });
  const dialog = page.getByRole("dialog");

  await page.getByTitle("Edit Handy").click();
  await expect(input).toHaveValue("Handy");
  await open.click();
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(input).toHaveValue("Handy");

  await open.click();
  await dialog.getByRole("textbox").fill("Docker = 도커");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(input).toHaveValue("");
  await expect(
    page.getByRole("button", { name: "Add", exact: true }),
  ).toBeVisible();
});

test("history marks how a dictation ended and what was on", async ({
  page,
}) => {
  const state = {
    typed_at_pause: false,
    is_request: false,
    ended_by: null,
    model: "cohere",
    type_on_pause_ms: 2000,
    end_on_request: true,
    own_voice_only: false,
    vad_enabled: true,
    auto_submit: null,
    korean_numbers_as_digits: true,
    filler_word_removal_enabled: true,
    translate_to_english: false,
  };
  const entry = (id: number, changes: object) => ({
    ...HISTORY.entries[0],
    id,
    dictation_state: { ...state, ...changes },
  });
  const entries = [
    entry(5, { typed_at_pause: true, is_request: true, ended_by: "request" }),
    entry(4, { typed_at_pause: true }),
    entry(3, { ended_by: "user", own_voice_only: true, auto_submit: "enter" }),
    // Finishing after a request needs typing at pauses.
    entry(2, { ended_by: "user", type_on_pause_ms: 0 }),
    // From before the state was kept.
    HISTORY.entries[0],
  ];
  const content = await openSection(page, "history", "en", {
    get_history_entries: { ...HISTORY, entries },
  });
  const marks = content.getByRole("list");
  await expect(marks).toHaveCount(4);
  const shown = await marks.evaluateAll((rows) =>
    rows.map((row) => [...row.children].map((mark) => mark.textContent)),
  );
  expect(shown).toEqual([
    ["Typed at a pause", "Ended after a request"],
    ["Typed at a pause", "Finish After a Request"],
    [
      "Ended by you",
      "Type at Pauses",
      "Finish After a Request",
      "Only My Voice",
      "Auto Submit",
    ],
    ["Ended by you"],
  ]);
});

test("history shows the raw letters under the ones that were corrected", async ({
  page,
}) => {
  const show = async (raw_text: string | null) => {
    await useFakeBackend(
      page,
      { ...EVERYTHING, app_language: "en" },
      {
        get_history_entries: {
          ...HISTORY,
          entries: [{ ...HISTORY.entries[0], raw_text }],
        },
      },
    );
    await sidebarEntry(page, SECTIONS.history.en).click();
    await expect(page.locator("p.select-text")).toBeVisible();
    return page
      .locator("[data-raw]")
      .evaluateAll((all) =>
        all.map((one) => [one.textContent, one.getAttribute("data-raw")]),
      );
  };

  expect(await show("안녕하세요. 음 회의는 세 시입니다.")).toEqual([
    ["", "음"],
    ["3", "세"],
  ]);
  expect(await page.locator("p.select-text").textContent()).toBe(
    HISTORY.entries[0].transcription_text,
  );
  expect(await show(" 안녕하세요. 회의는 3시입니다.\n")).toEqual([]);
  expect(await show(null)).toEqual([]);
});

const say = (count: string) => `회의는 ${count} 시입니다. `.repeat(60).trim();
for (const [kind, transcription_text, raw_text] of [
  ["a long corrected text folds with its raw letters", say("3"), say("세")],
  ["a long raw text folds under a short corrected one", "네.", say("세")],
]) {
  test(kind, async ({ page }) => {
    const entry = { ...HISTORY.entries[0], transcription_text, raw_text };
    await useFakeBackend(
      page,
      { ...EVERYTHING, app_language: "en" },
      { get_history_entries: { ...HISTORY, entries: [entry] } },
    );
    await sidebarEntry(page, SECTIONS.history.en).click();
    const shown = page.locator("p.select-text");
    const height = async () => (await shown.boundingBox())!.height;

    await expect(page.locator("[data-raw]").first()).toBeVisible();
    const folded = await height();
    await page.getByRole("button", { name: "Show more" }).click();
    expect(await height()).toBeGreaterThan(folded * 2);
    await page.getByRole("button", { name: "Show less" }).click();
    expect(await height()).toBe(folded);
  });
}

test("the history limit is saved once the input loses focus", async ({
  page,
}) => {
  await openSection(page, "advanced", "en");
  await sent(page);
  const input = page.getByRole("spinbutton");

  await input.fill("");
  await input.pressSequentially("100");
  expect(await sent(page)).toEqual([]);
  await input.blur();
  expect(await sent(page)).toEqual(['update_history_limit {"limit":100}']);

  await input.fill("20");
  await input.press("Enter");
  expect(await sent(page)).toEqual(['update_history_limit {"limit":20}']);

  await input.fill("");
  await input.blur();
  await expect(input).toHaveValue("20");
  expect(await sent(page)).toEqual([]);
  await expect(page.getByRole("dialog")).toBeHidden();
});

test("a history limit that deletes entries asks first", async ({ page }) => {
  await openSection(page, "advanced", "en", { get_history_limit_excess: 4 });
  await sent(page);
  const input = page.getByRole("spinbutton");
  const dialog = page.getByRole("dialog");

  await input.fill("3");
  await input.blur();
  await expect(dialog).toContainText("Number of entries: 4");
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(input).toHaveValue("7");
  expect(await sent(page)).toEqual([]);

  await input.fill("3");
  await input.blur();
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(input).toHaveValue("3");
  expect(await sent(page)).toEqual(['update_history_limit {"limit":3}']);
});
