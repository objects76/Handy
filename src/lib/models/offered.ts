/**
 * The models this build offers: Cohere Transcribe 2 and Whisper Large v3 Turbo
 * from @handy-computer/models, and TinyASR's from the file the Rust app compiles in. Import `catalog` from here,
 * not from the package, or models Handy doesn't offer show up in the picks,
 * the languages and the grades. Makes the same cut as
 * `transcription_models` in src-tauri/src/catalog/mod.rs.
 */
import {
  createCatalog,
  catalog as published,
  type CatalogData,
  type CatalogModel,
} from "@handy-computer/models";
import tinyasr from "../../../src-tauri/src/catalog/tinyasr.json";

const isOffered = (model: CatalogModel) =>
  // The other roles (the language detector) aren't models a user picks.
  model.role !== "asr" ||
  model.family === "cohere_v2" ||
  model.id === "whisper-large-v3-turbo";

export const catalog = createCatalog({
  ...published.data,
  models: [
    ...published.data.models.filter(isOffered),
    ...(tinyasr.models as unknown as CatalogModel[]),
  ],
  results: {
    ...published.data.results,
    ...(tinyasr.results as CatalogData["results"]),
  },
});
