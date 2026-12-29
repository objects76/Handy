import React from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { useDirectoryPath } from "@/hooks/useDirectoryPath";
import { SettingContainer } from "../../ui/SettingContainer";
import { PathDisplay } from "../../ui/PathDisplay";

export const LogDirectory: React.FC = () => {
  const { t } = useTranslation();
  const { path, loading, error } = useDirectoryPath(commands.getLogDirPath);

  const handleOpen = async () => {
    if (!path) return;
    try {
      await commands.openLogDir();
    } catch (openError) {
      console.error("Failed to open log directory:", openError);
    }
  };

  return (
    <SettingContainer
      title={t("settings.debug.logDirectory.title")}
      description={t("settings.debug.logDirectory.description")}
      layout="stacked"
    >
      {loading ? (
        <div className="animate-pulse">
          <div className="h-8 bg-wash rounded" />
        </div>
      ) : error ? (
        <div className="p-3 bg-error-wash border border-transparent rounded text-xs text-error">
          {t("errors.loadDirectory", { error })}
        </div>
      ) : (
        <PathDisplay path={path} onOpen={handleOpen} disabled={!path} />
      )}
    </SettingContainer>
  );
};
