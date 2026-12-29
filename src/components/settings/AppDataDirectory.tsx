import React from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { useDirectoryPath } from "@/hooks/useDirectoryPath";
import { SettingContainer } from "../ui/SettingContainer";
import { PathDisplay } from "../ui/PathDisplay";

export const AppDataDirectory: React.FC = () => {
  const { t } = useTranslation();
  const { path, loading, error } = useDirectoryPath(commands.getAppDirPath);

  const handleOpen = async () => {
    if (!path) return;
    try {
      await commands.openAppDataDir();
    } catch (openError) {
      console.error("Failed to open app data directory:", openError);
    }
  };

  if (loading) {
    return (
      <div className="animate-pulse">
        <div className="h-4 bg-line rounded w-1/3 mb-2"></div>
        <div className="h-8 bg-wash rounded"></div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="p-4 bg-error-wash border border-transparent rounded-lg">
        <p className="text-error text-sm">
          {t("errors.loadDirectory", { error })}
        </p>
      </div>
    );
  }

  return (
    <SettingContainer
      title={t("settings.about.appDataDirectory.title")}
      description={t("settings.about.appDataDirectory.description")}
      layout="stacked"
    >
      <PathDisplay path={path} onOpen={handleOpen} disabled={!path} />
    </SettingContainer>
  );
};
