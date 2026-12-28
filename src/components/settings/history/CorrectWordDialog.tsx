import React, { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "@/hooks/useSettings";
import { addCorrection, MAX_CUSTOM_WORD_LENGTH } from "@/lib/customWords";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { Input } from "../../ui/Input";

interface CorrectWordDialogProps {
  /** What was selected in the text, if anything. */
  selected: string;
  onClose: () => void;
}

/** Registers a word that came out wrong as a custom word. */
export const CorrectWordDialog: React.FC<CorrectWordDialogProps> = ({
  selected,
  onClose,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const [heard, setHeard] = useState(selected);
  const [term, setTerm] = useState("");
  const heardRef = useRef<HTMLInputElement>(null);
  const termRef = useRef<HTMLInputElement>(null);
  const customWords = getSetting("custom_words") || [];
  const updated = addCorrection(customWords, heard, term);

  const handleSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!updated) return;
    if (updated !== customWords) await updateSetting("custom_words", updated);
    onClose();
  };

  return (
    <Dialog
      open
      title={t("settings.history.correctWord")}
      description={t("settings.history.correctWordDescription")}
      closeLabel={t("common.close")}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      initialFocusRef={selected ? termRef : heardRef}
    >
      <form onSubmit={handleSubmit} className="flex flex-col gap-3">
        <label className="flex flex-col gap-1 text-sm">
          {t("settings.history.wordHeard")}
          <Input
            ref={heardRef}
            value={heard}
            onChange={(event) => setHeard(event.target.value)}
            maxLength={MAX_CUSTOM_WORD_LENGTH}
          />
        </label>
        <label className="flex flex-col gap-1 text-sm">
          {t("settings.history.wordCorrect")}
          <Input
            ref={termRef}
            value={term}
            onChange={(event) => setTerm(event.target.value)}
            maxLength={MAX_CUSTOM_WORD_LENGTH}
          />
        </label>
        <Button
          type="submit"
          className="self-end"
          disabled={!updated || isUpdating("custom_words")}
        >
          {t("settings.advanced.customWords.save")}
        </Button>
      </form>
    </Dialog>
  );
};
