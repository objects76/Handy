A copy of https://github.com/dkaraush/tinyasr at commit
39021c5372df3d311c9968583c60331e03ab097b: `src/`, `Cargo.toml`, `LICENSE`
(GPL-3.0) and `models/silero_vad.onnx.gz` (Silero VAD, MIT). Vendored because
the repository also holds over a gigabyte of models, and the crates.io release
predates the model files Handy downloads. To update, copy those files again and
bump the revision, size and hash in `src/catalog/tinyasr.json`.
