import React, { useEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import { useSettings } from "../../hooks/useSettings";
import { isComposingKeyEvent } from "../../lib/utils/keyboard";
import { Input } from "../ui/Input";
import { Button } from "../ui/Button";
import { SettingContainer } from "../ui/SettingContainer";
import { MAX_CUSTOM_WORD_LENGTH, normalizeCustomWord } from "@/lib/customWords";

export const CustomWords: React.FC = React.memo(() => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const [newWord, setNewWord] = useState("");
  // The word in the input box, when it is one from the list.
  const [editing, setEditing] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const customWords = getSetting("custom_words") || [];
  const normalizedWord = normalizeCustomWord(newWord);

  const stopEditing = () => {
    setEditing(null);
    setNewWord("");
  };

  // The word in the input box may have been removed from the file; saving it
  // would bring it back.
  const editingRemoved = editing !== null && !customWords.includes(editing);
  useEffect(() => {
    if (editingRemoved) stopEditing();
  }, [editingRemoved]);

  const handleSaveWord = () => {
    if (normalizedWord && normalizedWord.length <= MAX_CUSTOM_WORD_LENGTH) {
      if (normalizedWord !== editing && customWords.includes(normalizedWord)) {
        notify({
          title: t("settings.advanced.customWords.duplicate", {
            word: normalizedWord,
          }),
        });
        return;
      }
      updateSetting(
        "custom_words",
        editing !== null && customWords.includes(editing)
          ? customWords.map((word) =>
              word === editing ? normalizedWord : word,
            )
          : [...customWords, normalizedWord],
      );
      stopEditing();
    }
  };

  const handleEditWord = (word: string) => {
    setEditing(word);
    setNewWord(word);
    inputRef.current?.focus();
  };

  const handleRemoveWord = (wordToRemove: string) => {
    if (wordToRemove === editing) {
      stopEditing();
    }
    updateSetting(
      "custom_words",
      customWords.filter((word) => word !== wordToRemove),
    );
  };

  const handleOpenFile = async () => {
    const result = await commands.openCustomWordsFile();
    if (result.status === "error") {
      notify({
        title: t("settings.advanced.customWords.fileNotOpened"),
        detail: result.error,
      });
    }
  };

  const handleKeyPress = (e: React.KeyboardEvent) => {
    if (isComposingKeyEvent(e.nativeEvent)) return;
    if (e.key === "Enter") {
      e.preventDefault();
      handleSaveWord();
    } else if (e.key === "Escape" && editing !== null) {
      stopEditing();
    }
  };

  return (
    <>
      <SettingContainer
        title={t("settings.advanced.customWords.title")}
        description={t("settings.advanced.customWords.description")}
      >
        <div className="flex items-center gap-2">
          <Input
            ref={inputRef}
            type="text"
            className="max-w-40"
            value={newWord}
            onChange={(e) => setNewWord(e.target.value)}
            onKeyDown={handleKeyPress}
            placeholder={t("settings.advanced.customWords.placeholder")}
            variant="compact"
            disabled={isUpdating("custom_words")}
          />
          <Button
            onClick={handleSaveWord}
            disabled={
              !normalizedWord ||
              normalizedWord.length > MAX_CUSTOM_WORD_LENGTH ||
              isUpdating("custom_words")
            }
            variant="primary"
            size="md"
          >
            {editing !== null
              ? t("settings.advanced.customWords.save")
              : t("settings.advanced.customWords.add")}
          </Button>
        </div>
      </SettingContainer>
      <div className="px-4 p-2 flex flex-wrap items-center gap-1">
        {customWords.map((word) => (
          <span
            key={word}
            className={`inline-flex items-center gap-1 rounded-md border px-2 py-1 text-xs font-medium ${
              word === editing
                ? "border-logo-primary bg-logo-primary/10"
                : "border-line bg-wash"
            }`}
          >
            <button
              type="button"
              onClick={() => handleEditWord(word)}
              disabled={isUpdating("custom_words")}
              className="cursor-pointer hover:text-logo-primary"
              title={t("settings.advanced.customWords.edit", { word })}
            >
              {word}
            </button>
            <button
              type="button"
              onClick={() => handleRemoveWord(word)}
              disabled={isUpdating("custom_words")}
              className="cursor-pointer text-ink-3 hover:text-logo-primary"
              aria-label={t("settings.advanced.customWords.remove", {
                word,
              })}
            >
              <X className="h-3 w-3" aria-hidden="true" />
            </button>
          </span>
        ))}
        <Button
          onClick={handleOpenFile}
          disabled={isUpdating("custom_words")}
          variant="secondary"
          size="sm"
          className="ms-auto"
        >
          {t("settings.advanced.customWords.editAsText")}
        </Button>
      </div>
    </>
  );
});
