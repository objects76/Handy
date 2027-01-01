A copy of https://github.com/dkaraush/tinyasr at commit
39021c5372df3d311c9968583c60331e03ab097b: `src/`, `Cargo.toml`, `LICENSE`
(GPL-3.0) and `models/silero_vad.onnx.gz` (Silero VAD, MIT). Vendored because
the repository also holds over a gigabyte of models, and the crates.io release
predates the model files Handy downloads. To update, copy those files again,
bump the revision, size and hash in `src/catalog/tinyasr.json`, and put back
Handy's one change:

- `Transcription::set_blank_penalty` (`src/file.rs`), passed down to the beam
  search in `src/model.rs`. Handy uses it to decode a recording again when it
  came back empty.
