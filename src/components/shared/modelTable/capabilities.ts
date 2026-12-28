import { Languages, Radio as LiveIcon } from "lucide-react";
import { catalog } from "@/lib/models/offered";

/**
 * What a model can do besides transcribe: its icon, and its flag on a table
 * model and in the catalog's `capabilities`. Words under `modelTable.tags`.
 */
export const CAPABILITIES = {
  preview: { Icon: LiveIcon, flag: "streaming" },
  translate: { Icon: Languages, flag: "translate" },
} as const;

export type Capability = keyof typeof CAPABILITIES;

/** The ones some offered model has, so no filter is left that matches nothing. */
export const CAPABILITY_KEYS = (
  Object.keys(CAPABILITIES) as Capability[]
).filter((key) =>
  catalog.models.some(
    (m) => m.role === "asr" && m.capabilities[CAPABILITIES[key].flag],
  ),
);
