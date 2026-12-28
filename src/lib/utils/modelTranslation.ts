import type { TFunction } from "i18next";
import type { ModelInfo } from "@/bindings";

/** A model's description: the catalog's, or a translated note for a custom one. */
export const modelDescription = (model: ModelInfo, t: TFunction): string =>
  model.is_custom ? t("onboarding.customModelDescription") : model.description;
