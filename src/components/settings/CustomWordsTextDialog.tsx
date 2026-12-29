import React, { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "@/hooks/useSettings";
import {
  MAX_CUSTOM_WORD_LENGTH,
  parseCustomWordLines,
} from "@/lib/customWords";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Textarea } from "../ui/Textarea";

interface CustomWordsTextDialogProps {
  onSaved: (words: string[]) => void;
  onClose: () => void;
}

/** Edits the whole list of custom words as text, one entry per line. */
export const CustomWordsTextDialog: React.FC<CustomWordsTextDialogProps> = ({
  onSaved,
  onClose,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const [initialText] = useState(() =>
    (getSetting("custom_words") || []).join("\n"),
  );
  const [text, setText] = useState(initialText);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const { words, tooLongLine } = parseCustomWordLines(text);
  const changed = text !== initialText;

  const handleSave = async () => {
    await updateSetting("custom_words", words);
    onSaved(words);
    onClose();
  };

  return (
    <Dialog
      open
      title={t("settings.advanced.customWords.title")}
      description={t("settings.advanced.customWords.editAsTextDescription")}
      closeLabel={t("common.close")}
      // Escape or a stray click must not throw away what was typed.
      dismissible={!changed}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      initialFocusRef={textRef}
      className="max-w-2xl"
      contentFades={false}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("settings.postProcessing.prompts.cancel")}
          </Button>
          <Button
            onClick={handleSave}
            disabled={
              !changed || tooLongLine !== null || isUpdating("custom_words")
            }
          >
            {t("settings.advanced.customWords.save")}
          </Button>
        </>
      }
    >
      <Textarea
        ref={textRef}
        className="block w-full font-mono"
        rows={14}
        value={text}
        onChange={(event) => setText(event.target.value)}
        aria-label={t("settings.advanced.customWords.title")}
        aria-invalid={tooLongLine !== null}
        placeholder={"Kubeflow = 쿠브플로, 큐브플로우\n박서연\nHandy"}
        spellCheck={false}
        autoCorrect="off"
        autoCapitalize="off"
      />
      {tooLongLine !== null && (
        <p role="alert" className="mt-2 text-sm text-red-500">
          {t("settings.advanced.customWords.lineTooLong", {
            line: tooLongLine,
            max: MAX_CUSTOM_WORD_LENGTH,
          })}
        </p>
      )}
    </Dialog>
  );
};
