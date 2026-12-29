import { useEffect, useState } from "react";
import type { Result } from "@/bindings";

interface DirectoryPath {
  path: string;
  loading: boolean;
  error: string | null;
}

/** The path `load` gives. `load` has to stay the same between renders. */
export const useDirectoryPath = (
  load: () => Promise<Result<string, string>>,
): DirectoryPath => {
  const [state, setState] = useState<DirectoryPath>({
    path: "",
    loading: true,
    error: null,
  });

  useEffect(() => {
    load()
      .then((result) => {
        if (result.status !== "ok") throw new Error(result.error);
        setState({ path: result.data, loading: false, error: null });
      })
      .catch((error) =>
        setState({
          path: "",
          loading: false,
          error: error instanceof Error ? error.message : String(error),
        }),
      );
  }, [load]);

  return state;
};
