import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";

/** Handy's version, empty until it's known. */
export const useAppVersion = (): string => {
  const [version, setVersion] = useState("");

  useEffect(() => {
    getVersion()
      .then(setVersion)
      .catch((error) => console.error("Failed to get app version:", error));
  }, []);

  return version;
};
