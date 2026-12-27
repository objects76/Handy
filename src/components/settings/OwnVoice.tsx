import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Trash2 } from "lucide-react";
import { commands, events } from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { notify } from "@/stores/noticeStore";
import { Button } from "../ui/Button";
import { SettingContainer } from "../ui/SettingContainer";
import { Switch } from "../ui/Switch";

interface OwnVoiceProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

/** Leaves other people's voices out of dictation, once the user's is registered. */
export const OwnVoice: React.FC<OwnVoiceProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, refreshSettings } =
    useSettings();
  const [registered, setRegistered] = useState(false);
  const [registering, setRegistering] = useState(false);
  // How much of the recording is done. Null until the microphone is on.
  const [progress, setProgress] = useState<number | null>(null);
  const title = t("settings.general.ownVoice.title");

  useEffect(() => {
    void commands.isOwnVoiceRegistered().then(setRegistered);
    const unlisten = events.ownVoiceProgress.listen(({ payload }) =>
      setProgress(payload),
    );
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, []);

  const register = async () => {
    setProgress(null);
    setRegistering(true);
    const result = await commands.registerOwnVoice();
    setRegistering(false);
    if (result.status === "error" || result.data === "too_short") {
      notify({
        title: t("settings.general.ownVoice.failed"),
        detail:
          result.status === "error"
            ? result.error
            : t("settings.general.ownVoice.tooShort"),
      });
    }
    setRegistered(await commands.isOwnVoiceRegistered());
    await refreshSettings();
  };

  const remove = async () => {
    const result = await commands.deleteOwnVoice();
    if (result.status === "error") {
      notify({ title: result.error });
    }
    setRegistered(await commands.isOwnVoiceRegistered());
    await refreshSettings();
  };

  // Without a registered voice there is nothing to tell apart, so turning it
  // on starts with registering one.
  const handleChange = (on: boolean) => {
    if (on && !registered) {
      void register();
    } else {
      void updateSetting("own_voice_only", on);
    }
  };

  const removeLabel = t("settings.general.ownVoice.remove");

  return (
    <div>
      <SettingContainer
        title={title}
        description={t("settings.general.ownVoice.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <div className="flex items-center gap-3">
          {registering ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void commands.cancelOwnVoiceRegistration()}
            >
              {t("settings.models.cancel")}
            </Button>
          ) : (
            <>
              {registered && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => void remove()}
                  title={removeLabel}
                  aria-label={removeLabel}
                >
                  <Trash2 className="size-4" aria-hidden="true" />
                </Button>
              )}
              <Button
                variant="secondary"
                size="sm"
                onClick={() => void register()}
              >
                {t(
                  registered
                    ? "settings.general.ownVoice.registerAgain"
                    : "settings.general.ownVoice.register",
                )}
              </Button>
            </>
          )}
          <Switch
            checked={registered && (getSetting("own_voice_only") ?? false)}
            onChange={handleChange}
            disabled={registering || isUpdating("own_voice_only")}
            ariaLabel={title}
          />
        </div>
      </SettingContainer>
      {registering && (
        <div className="px-4 pb-3 space-y-2" role="status">
          <p className="text-sm text-ink-2">
            {t(
              progress === null
                ? "settings.general.ownVoice.preparing"
                : "settings.general.ownVoice.speak",
            )}
          </p>
          <div className="h-1.5 overflow-hidden rounded-full bg-line">
            <div
              className="h-full bg-logo-primary transition-[width] duration-200 ease-linear"
              style={{ width: `${(progress ?? 0) * 100}%` }}
            />
          </div>
        </div>
      )}
    </div>
  );
};
