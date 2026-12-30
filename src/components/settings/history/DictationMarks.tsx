import React from "react";
import { useTranslation } from "react-i18next";
import type { DictationState } from "@/bindings";
import { Tag } from "../../shared/Tag";

/**
 * How a dictation was typed and how its recording ended, then the settings
 * that were on. A setting the first two already tell about isn't repeated.
 */
export const DictationMarks: React.FC<{ state: DictationState }> = ({
  state,
}) => {
  const { t } = useTranslation();

  const happened: string[] = [];
  if (state.typed_at_pause) {
    happened.push(t("settings.history.marks.typedAtPause"));
  }
  if (state.ended_by) {
    happened.push(t(`settings.history.marks.endedBy.${state.ended_by}`));
  }

  const settings: string[] = [];
  // Finishing after a request does nothing without typing at pauses.
  const typesAtPauses = (state.type_on_pause_ms ?? 0) > 0;
  if (typesAtPauses && !state.typed_at_pause) {
    settings.push(t("settings.general.typeOnPause.title"));
  }
  if (typesAtPauses && state.end_on_request && state.ended_by !== "request") {
    settings.push(t("settings.general.endOnRequest.title"));
  }
  if (state.own_voice_only) {
    settings.push(t("settings.general.ownVoice.title"));
  }
  if (state.auto_submit) {
    settings.push(t("settings.advanced.autoSubmit.title"));
  }
  if (happened.length + settings.length === 0) return null;

  return (
    <ul className="flex flex-wrap gap-1">
      {happened.map((mark) => (
        <li key={mark} className="flex">
          <Tag className="border-transparent bg-line text-text">{mark}</Tag>
        </li>
      ))}
      {settings.map((mark) => (
        <li key={mark} className="flex">
          <Tag>{mark}</Tag>
        </li>
      ))}
    </ul>
  );
};
