# Third-party notices

Katniss is MIT-licensed (see `LICENSE`). It builds on, or builds and downloads, the following. Each keeps its own
license; model weights are downloaded by the scripts in this repository and are **not** redistributed here.

| Component | Used for | License |
|---|---|---|
| [DigUp](https://github.com/ARahim3/DigUp) (`upstream/` submodule), Copyright (c) 2026 Abdur Rahim | The panel's search and index is a Linux port of it (`docs/panel/PORT-MAP.md`) | MIT |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | The GPU embedding worker (`cpp/`, `scripts/build-llama.sh`), built from a pinned tag | MIT |
| [whisper.cpp](https://github.com/ggml-org/whisper.cpp) | Local transcription of meetings and voice requests | MIT |
| [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) | Speaker segmentation and voiceprints (`native/build.sh`) | Apache-2.0 |
| [Lucide](https://lucide.dev) icons (`ui/qml/Katniss/icons/lucide/`) | UI icons; its license file is kept beside them | ISC |
| Speech and embedding models (EmbeddingGemma, Whisper, Silero VAD, speaker models, TTS voices) | Downloaded on first use or by `scripts/download-models.sh` and `native/*.sh` | Each model's own license; check it before redistributing |
| Rust crates in `Cargo.lock` | Everything else | Their own licenses (`cargo tree`, `cargo license`) |

If a license above is stated wrongly, please open an issue.
