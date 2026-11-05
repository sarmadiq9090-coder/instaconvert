# InstaConvert model files (release `models-v1`)

Files here are published as assets of the GitHub release `models-v1` by
`.github/workflows/models.yml`, so the app's pinned model manifest
(`crates/models/src/lib.rs`) has a stable URL. Every file is checked against its sha256
before use; the release is never marked "latest".

| File | sha256 | Size | Licence | Origin |
|---|---|---|---|---|
| indic_crnn_v1.onnx | f5120093edca3baa3cd81a7cbed1a0acdd45282eae0c3185704aac0c4518e4a7 | 1,449,753 | Apache-2.0 | Trained by the InstaConvert project on synthetic Arabic-Indic digit crops rendered from OFL fonts (no real documents) |
