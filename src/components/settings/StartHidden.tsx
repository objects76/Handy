import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { useOsType } from "../../hooks/useOsType";
import { useSettings } from "../../hooks/useSettings";
import { SettingToggle } from "./SettingControls";

export const StartHidden: React.FC = () => {
  const { t } = useTranslation();
  const osType = useOsType();
  const { getSetting } = useSettings();
  const [noTrayFlag, setNoTrayFlag] = useState(false);

  useEffect(() => {
    commands.isNoTrayFlagSet().then(setNoTrayFlag);
  }, []);

  // Windows/Linux without a tray: closing quits, so there's nothing to start
  // hidden into. Shown off; the saved value is kept for when the tray returns.
  const trayEnabled = (getSetting("show_tray_icon") ?? true) && !noTrayFlag;
  const unavailable = osType !== "macos" && !trayEnabled;

  return (
    <SettingToggle
      setting="start_hidden"
      fallback={false}
      disabled={unavailable}
      forceOff={unavailable}
      label={t("settings.advanced.startHidden.label")}
      description={
        unavailable
          ? t("settings.advanced.startHidden.needsTray")
          : t("settings.advanced.startHidden.description")
      }
      tooltipPosition="bottom"
    />
  );
};
