import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";

/** A lower limit that waits for the user's word, as it deletes entries. */
interface PendingLimit {
  limit: number;
  deletes: number;
}

export const HistoryLimit: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const historyLimit = getSetting("history_limit") ?? 5;
  // What is typed, until the input loses focus. On the way to 100 it is 1, and
  // saving that would delete all but one entry.
  const [typed, setTyped] = useState<string | null>(null);
  const [pending, setPending] = useState<PendingLimit | null>(null);

  const save = async (limit: number) => {
    await updateSetting("history_limit", limit);
    setTyped(null);
  };

  const handleBlur = async () => {
    const limit = parseInt(typed ?? "", 10);
    if (isNaN(limit) || limit < 0 || limit === historyLimit) {
      setTyped(null);
      return;
    }
    const deletes = await commands.getHistoryLimitExcess(limit);
    if (deletes.status === "error") {
      console.error("Failed to check the history limit:", deletes.error);
      setTyped(null);
    } else if (deletes.data > 0) {
      setPending({ limit, deletes: deletes.data });
    } else {
      await save(limit);
    }
  };

  const cancel = () => {
    setPending(null);
    setTyped(null);
  };

  return (
    <SettingContainer
      title={t("settings.debug.historyLimit.title")}
      description={t("settings.debug.historyLimit.description")}
      layout="horizontal"
    >
      <div className="flex items-center space-x-2">
        <Input
          type="number"
          min="0"
          max="1000"
          value={typed ?? historyLimit}
          onChange={(event) => {
            setTyped(event.target.value);
            // The arrows can change the number without focusing the input,
            // which then would never lose focus either.
            event.target.focus();
          }}
          onBlur={handleBlur}
          onKeyDown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
          }}
          disabled={isUpdating("history_limit")}
          className="w-20"
        />
        <span className="text-sm text-text">
          {t("settings.debug.historyLimit.entries")}
        </span>
      </div>
      {pending && (
        <Dialog
          open
          title={t("settings.debug.historyLimit.confirmTitle")}
          closeLabel={t("common.close")}
          onOpenChange={cancel}
          size="sm"
          contentFades={false}
          footer={
            <>
              <Button variant="secondary" onClick={cancel}>
                {t("settings.postProcessing.prompts.cancel")}
              </Button>
              <Button
                variant="danger"
                onClick={() => {
                  setPending(null);
                  void save(pending.limit);
                }}
              >
                {t("common.delete")}
              </Button>
            </>
          }
        >
          <p className="text-sm text-text [&:lang(ko)]:break-keep">
            {t("settings.debug.historyLimit.confirmDescription", {
              number: pending.deletes,
            })}
          </p>
        </Dialog>
      )}
    </SettingContainer>
  );
};
