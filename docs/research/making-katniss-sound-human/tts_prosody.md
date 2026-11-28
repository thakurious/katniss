# Expressive, situation-dependent local TTS (focus: Qwen3-TTS 0.6B Base via qwen3-tts.cpp)

Research date: 2026-11-28. Setup assumed from the brief: Qwen3-TTS-12Hz-0.6B-Base Q8_0 GGUF through predict-woo/qwen3-tts.cpp on Vulkan (Arc 140V), one reference clip per persona (made with 1.7B VoiceDesign), fixed speaker embedding, temperature 0.6, streamed, about 1.03 to 1.05x real time warm.

## Q1. What emotion/style control does the Qwen3-TTS family offer, and what does qwen3-tts.cpp expose?

### Takeaway
Only the **1.7B VoiceDesign** and **1.7B CustomVoice** models are officially instruction-controllable ("say it angrily"). The **0.6B (and 1.7B) Base clone models take no instruction**: style comes only from the reference clip (best in in-context mode, with the transcript) and from the text itself. qwen3-tts.cpp supports `--instruct` only with a VoiceDesign model, and supports Base cloning in two modes: x-vector only, or in-context with `--ref-text`/`--ref-code`. It has no CustomVoice support.

### Cited Findings
- Official release table (released 2026-01-22): instruction control is marked only for `Qwen3-TTS-12Hz-1.7B-VoiceDesign` and `Qwen3-TTS-12Hz-1.7B-CustomVoice`. `0.6B-CustomVoice` (9 preset timbres), `1.7B-Base` and `0.6B-Base` (described as "3-second voice clone", fine-tunable) have no instruction mark. A code comment in the same README says `generate_custom_voice` works for "1.7B/0.6B-CustomVoice" with an optional `instruct`, so the README contradicts itself on 0.6B CustomVoice. — [QwenLM/Qwen3-TTS README](https://github.com/QwenLM/Qwen3-TTS)
- API shapes: `generate_custom_voice(text, language, speaker, instruct=...)`, `generate_voice_design(text, language, instruct=<voice description>)`, `generate_voice_clone(text, language, ref_audio, ref_text | voice_clone_prompt, x_vector_only_mode)`. The clone path has no `instruct` parameter. `x_vector_only_mode=True` uses only the speaker embedding and "cloning quality may be reduced." — [QwenLM/Qwen3-TTS README](https://github.com/QwenLM/Qwen3-TTS)
- The README claims "adaptive control of tone, speaking rate, and emotional expression based on instructions and text semantics". No dedicated emotion or speaking-rate benchmark is published. — [QwenLM/Qwen3-TTS README](https://github.com/QwenLM/Qwen3-TTS)
- Instruction following (InstructTTSEval, English APS/DSD/RP): 1.7B VoiceDesign 82.9/82.4/68.4, 1.7B CustomVoice 77.3/77.1/63.7, GPT-4o-mini-tts 76.4/74.3/54.8. — [QwenLM/Qwen3-TTS README](https://github.com/QwenLM/Qwen3-TTS)
- Technical report (arXiv 2601.15621): instructions are prepended in ChatML ("we prepend user-provided instructions containing fine-grained control signals to the input sequences"). A "probabilistically activated thinking pattern" is used in training to improve instruction following. Voice cloning works "via a speaker embedding, enabling real-time cloning" or "via in-context learning, which better preserves prosody." Speaking rate, laughter and breaths are not mentioned. Future work: "explore more granular stylistic controls." — [Qwen3-TTS Technical Report](https://arxiv.org/html/2601.15621)
- Community check of the Base model: passing an instruction to Base clone had no audible effect (HF discussion #38, opened Feb 2026). A later static code read (Oct 3, 2026, of upstream commit `022e286`) found that VoiceDesign and 1.7B CustomVoice tokenize the instruction but the clone path does not, so design-then-clone gives no adjustable emotion or pacing. No Qwen staff replied. — [HF discussion #38](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice/discussions/38)
- Armin Ronacher (2026-10-29, `qwen-tts` 0.1.1, Apple MPS): "there is no documented way to clone a voice and direct it with instructions." His workaround: take the Base speaker embedding (a 2048-float vector) and pass it to **1.7B CustomVoice** as `voice_clone_prompt`, plus an instruction such as "Speak in a sad, sorrowful tone". This works because the transformer weights of the two models "are nearly identical." His verdict: "Instructions work on cloned voices, but less reliably than on the built-in speakers", and how well it works depends on the emotion. He also blended embeddings (a norm-preserving weighted average) and moved one along a learned axis (a female-minus-male mean). — [Custom Voices With Qwen3-TTS](https://lucumr.pocoo.org/2026/10/29/qwen3-custom-voices/)
- A pure-C community port ("WDELTA" `.qvoice` format, stored weight deltas) makes a Base clone usable inside CustomVoice: "On 1.7B + WDELTA you can finally combine `--instruct` with a cloned voice." Instruct support is listed only for 1.7B. The author says "instruct modulates rhythm, pacing, and emphasis" while identity stays constant, but gives no measurements. A WDELTA file is about 785 MB for 0.6B. — [DEV Community: Extending Qwen3-TTS](https://dev.to/gabrielemastrapasqua/extending-qwen3-tts-clone-voices-once-reuse-everywhere-pure-c-271o)
- qwen3-tts.cpp links the 0.6B-Base and VoiceDesign models only. Its flags: `-r` (reference, ECAPA-TDNN x-vector), `--ref-text` ("enables in-context cloning"), `--ref-code` (precomputed codec tokens for the reference; needs `--ref-text`), `--instruct` ("needs a VoiceDesign model"), `--stream`, `--temperature` (default 0.9), `--top-k` (50), `--top-p` (1.0, "currently parsed by the CLI but not yet wired into transformer sampling"), `--repetition-penalty` (1.05, on codebook 0), `--max-tokens` (4096). No CustomVoice or 1.7B Base is mentioned. Profiling example: the code predictor is about 71% of generation time. — [predict-woo/qwen3-tts.cpp](https://github.com/predict-woo/qwen3-tts.cpp)

### Inferences
- On the current 0.6B Base, **there is no instruction knob at all**. The only ways to vary emotion per utterance are: (a) which reference clip, and in which mode (ICL rather than x-vector), (b) the text, and (c) sampling.
- If the setup today uses only the fixed speaker embedding (x-vector mode, no `--ref-text`), the reference clip contributes timbre but little prosody. Switching to in-context mode is the first thing to try, since the report says ICL "better preserves prosody."
- Running VoiceDesign per utterance with `--instruct` would give real emotion control. But VoiceDesign invents a voice from a description each time, so the persona's identity would drift between utterances. It is also 1.7B, about 2.8x the parameters of 0.6B. With 0.6B already only about 1.04x real time on this iGPU, 1.7B is very likely below real time here and would break streaming (not measured).
- The "clone, then instruct" route (Ronacher, WDELTA) needs **1.7B CustomVoice**, which qwen3-tts.cpp does not support. It would mean either porting CustomVoice into qwen3-tts.cpp (the architectures are close, so this is plausible engineering work) or running Python `qwen-tts` plus PyTorch on XPU or CPU. Either is a **new dependency or model** (ask the human), and it has the 1.7B speed problem above.

### Gaps
- No measured RTF for any 1.7B Qwen3-TTS model on an Intel Arc iGPU or via GGML Vulkan.
- Whether 0.6B CustomVoice accepts instructions: the README contradicts itself, and I found no test.
- No published evaluation of how well a reference clip's emotion carries over in Qwen3-TTS ICL mode versus x-vector mode.

## Q2. Reference-clip techniques: does cloning from different emotional takes of the same persona carry the emotion while keeping identity? How do multi-emotion voice banks work in other engines?

### Takeaway
In LLM and flow-matching cloning TTS, the output's emotion largely follows the reference clip: "monotone reference, monotone clone." So a **per-persona bank of emotional takes** (calm, pleased, concerned, apologetic, excited, ...), chosen per utterance and used in in-context mode, is the cheapest real emotion control on the 0.6B Base. Engines built for this (IndexTTS2) take the timbre prompt and the emotion prompt as separate inputs. Qwen3-TTS Base does not, so identity and emotion come from the same clip and must be designed to match.

### Cited Findings
- Qwen3-TTS: ICL cloning (reference audio plus transcript) "better preserves prosody" than the speaker embedding alone. — [Qwen3-TTS Technical Report](https://arxiv.org/html/2601.15621)
- Official design-then-clone workflow: make a reference clip with VoiceDesign, build a reusable prompt with `create_voice_clone_prompt`, then call `generate_voice_clone(voice_clone_prompt=...)`. This is "especially useful when you want a consistent character voice across many lines," and reusing the prompt avoids "re-extracting features every time." — [QwenLM/Qwen3-TTS README](https://github.com/QwenLM/Qwen3-TTS)
- Practitioner guide: a monotone reference reading produces monotone clones, while an expressive clip gives the model more prosodic variation to work with. — [ocdevel Qwen3-TTS Voice Cloning Guide (2026-03)](https://ocdevel.com/blog/20260302-qwen-tts-voice-cloning) (note: this guide's parameter section was corrected after publication)
- Ronacher: matching the recording setup matters (a lapel-mic clone sounded hollow next to a designed voice). Embeddings can be blended, and a blend can be "baked" into a new audio file used as a single reference, though baking does not reproduce the blend exactly. — [Custom Voices With Qwen3-TTS](https://lucumr.pocoo.org/2026/10/29/qwen3-custom-voices/)
- Speaker encoder sensitivity: the encoder "picks up everything in the reference clip," including background music or a second speaker, so clean the input first. — [DEV Community: Extending Qwen3-TTS](https://dev.to/gabrielemastrapasqua/extending-qwen3-tts-clone-voices-once-reuse-everywhere-pure-c-271o)
- F5-TTS paper: the model closely mimics the reference audio but "lacks fine-grained control of paralinguistic details, e.g. emotion", so emotion comes along with the reference. — [F5-TTS paper](https://arxiv.org/pdf/2410.06885)
- IndexTTS2 separates timbre and emotion. Users "may also provide a separate emotion prompt, even from a different speaker, allowing the model to reconstruct the target timbre while conveying the desired emotion." Emotion can also come from natural-language text, or from an 8-float `emo_vector` [happy, angry, sad, afraid, disgusted, melancholic, surprised, calm]. `emo_alpha` (default 1.0) scales the emotion reference's strength. — [IndexTTS2 paper](https://arxiv.org/html/2506.21619v2); [indextts2-inference on PyPI](https://pypi.org/project/indextts2-inference/)
- Other research systems take separate style and speaker references (StyleFusion-TTS) or combine several references (MPE-TTS). — found via search, papers not read in full: [arXiv 2409.15741](https://web3.arxiv.org/pdf/2409.15741), [arXiv 2505.18453](https://arxiv.org/pdf/2505.18453v1.pdf)

### Inferences
- Concrete recipe with today's stack, needing no new dependencies:
  1. For each persona, generate 4 to 8 takes with 1.7B VoiceDesign offline. Keep the persona's base description fixed and append only an emotion clause (for example "...speaking softly, apologetic", "...brightly pleased", "...concerned, slower"). Have each take say a sentence whose words match that emotion (an apology for "apologetic"), since text semantics also drive prosody. Use 5 to 15 s, clean, same loudness.
  2. Check that identity holds. Compute ECAPA x-vector cosine similarity between each take and the neutral take; qwen3-tts.cpp already has the ECAPA encoder. Reject takes that drift. One option is to keep the **neutral take's x-vector for timbre** and use the emotional take only as the ICL prompt. That would need a small code change if qwen3-tts.cpp derives both from `-r`.
  3. Precompute `--ref-code` for every take, so per-utterance switching costs no reference encoding.
  4. Choose the take per utterance from a tag the assistant's model emits, or from a cheap classifier on the reply text (apology, good news, warning, question, neutral).
- Expect a cost: ICL prepends the reference codes and transcript, so the prompt gets longer (about 12.5 codec frames per second of reference, at 12 Hz). That raises prefill time and possibly first-audio latency. Shorter emotional takes (about 5 to 8 s) limit this. This is not measured for qwen3-tts.cpp.
- Risk: in ICL mode, the model sometimes carries the reference's pacing or ending prosody into the start of the continuation. Listen for that. This comes from general experience with ICL TTS and has no source.

### Gaps
- I found no source documenting GPT-SoVITS, Fish Speech or XTTS "emotion bank" practices specifically (for example, GPT-SoVITS's auxiliary reference audios). I found no direct comparison of emotion transfer strength across these engines.
- No measurement of identity preservation (speaker similarity) across emotional VoiceDesign takes of one description.

## Q3. Text-side prosody control: what works with LLM-based TTS, and what does Qwen3-TTS respond to?

### Takeaway
Qwen3-TTS has **no documented non-verbal tags** (no `[laugh]` or `<sigh>`). It claims only that prosody adapts to "text semantics." Text shaping (punctuation, sentence length, interjections, how a reply is written) is therefore the main free lever on the 0.6B Base, but its effect on Qwen3-TTS is undocumented and must be tested by ear. The engines that do have tags each use their own set: Chatterbox Turbo `[laugh] [chuckle] [cough]`..., Orpheus `<laugh> <sigh>`..., CosyVoice 2/3 `[laughter] [breath] <strong>…</strong>`.

### Cited Findings
- Qwen3-TTS claims "adaptive control of tone, speaking rate, and emotional expression based on instructions and text semantics". The backbone "integrates text features with preceding speech tokens." The report does not mention laughter, breath or speaking-rate tags. — [QwenLM/Qwen3-TTS README](https://github.com/QwenLM/Qwen3-TTS); [Qwen3-TTS Technical Report](https://arxiv.org/html/2601.15621)
- Chatterbox Turbo (350M, English): paralinguistic tags are native to Turbo ("[cough], [laugh], [chuckle], and more"), placed inline, for example "...calling you back [chuckle], have you got one minute...". NVIDIA's GGML port lists `[laugh]`, `[chuckle]`, `[sigh]`, `[clear throat]`, `[shush]`, `[cough]`, `[groan]`, `[sniff]`, `[gasp]` for Turbo only. The multilingual tokenizer lacks them. — [ResembleAI/chatterbox-turbo model card](https://huggingface.co/ResembleAI/chatterbox-turbo); [NVIDIA ACE Chatterbox GGML guide (updated 2026-07-08)](https://docs.nvidia.com/ace-for-games/chatterbox-tts/programming-guide-tts-chatterbox.html)
- Orpheus 3B: emotive tags `<laugh>`, `<chuckle>`, `<sigh>`, `<cough>`, `<sniffle>` (community cards add `<groan>`, `<yawn>`, `<gasp>`). — [lex-au/Orpheus-3b-FT-Q8_0.gguf card](https://huggingface.co/lex-au/Orpheus-3b-FT-Q8_0.gguf)
- CosyVoice2-0.5B instruct supports `<laughter></laughter>`, `<strong></strong>`, `[laughter]`, `[breath]`, with `<strong>` used for word stress. The full tag list is in `cosyvoice/tokenizer/tokenizer.py`. — [CosyVoice2-0.5B model card](https://huggingface.co/FunAudioLLM/CosyVoice2-0.5B)
- Practitioner guidance for voice design: a detailed style prompt ("conversational, warm, energetic, thoughtful") shapes delivery. This applies to VoiceDesign or CustomVoice instructions, not to the Base clone. — [Medium: Long-form TTS with Qwen3](https://medium.com/data-science-collective/high-quality-long-form-tts-with-qwen3-open-weight-models-cdd6e3d00df0)

### Inferences
- Things worth A/B testing on the 0.6B Base, all free:
  - **Write replies for speaking.** Short sentences, one idea each. A question ending in "?" for rising intonation. Exclamation only for real enthusiasm.
  - **Comma and full stop placement** to control pauses. Splitting into separate sentences gives a longer pause and a fresh pitch reset.
  - **Discourse markers** at the start of a turn ("Okay, so...", "Hm, let me check.", "Ah, got it.", "Sorry, ...") to carry stance. LLM-based TTS models usually render these with fitting intonation, because training speech contains them.
  - **Ellipses and dashes:** test them, since some LLM TTS models render "..." as a hesitant pause and others ignore it or babble.
  - **Avoid** ALL CAPS (it may be spelled out), raw tags like `[laugh]` (Qwen3-TTS was not trained on them, so they may be read aloud or cause artifacts), and markdown, lists or symbols.
- The assistant's prompt (what the model reads) can ask for "speakable" replies with natural interjections. That is cheap, and it aligns with how the reply text itself drives Qwen3-TTS prosody.
- Splitting replies into sentence-level chunks and synthesizing each with a reference matched to that sentence's emotion is possible within streaming, since synthesis is per chunk anyway. Changing the ICL reference mid-reply could cause audible timbre or loudness jumps; test it.

### Gaps
- I found no source testing Qwen3-TTS's response to ellipses, dashes, capitalization, interjections or non-verbal tokens. These need local listening tests.
- I found no Qwen3-TTS breath or laughter token, and no evidence that it produces laughter from the text "haha".

## Q4. Sampling: temperature/top-p vs expressiveness and stability

### Takeaway
The official default is **temperature 0.9, top_k 50, top_p 1.0, repetition penalty 1.05**, for both the talker and the sub-talker. The 0.6 in use is well below that. Lower temperature is the usual cause of flat, averaged prosody in codec LMs, so raising it to 0.75 to 0.9 is the zero-cost first experiment, watched for babble and word errors. Note that `--top-p` is not wired into sampling in qwen3-tts.cpp.

### Cited Findings
- Official `generation_config.json` (1.7B CustomVoice): temperature 0.9, top_k 50, top_p 1.0, repetition_penalty 1.05. The sub-talker uses the same 0.9 / 50 / 1.0 with sampling on. — [generation_config.json](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice/blob/main/generation_config.json) (via search summary; also matches qwen3-tts.cpp defaults in [its README](https://github.com/predict-woo/qwen3-tts.cpp))
- Tuning advice: raise temperature to 0.8 to 0.9 if output sounds flat, lower it to 0.5 to 0.6 if unstable or garbled. — [Medium: Long-form TTS with Qwen3](https://medium.com/data-science-collective/high-quality-long-form-tts-with-qwen3-open-weight-models-cdd6e3d00df0)
- LoRA fine-tuning write-up: temperature 0.8 with top_k 30 as "community-validated", noting lower temperature means more stability and less expressiveness. — [Instavar: Qwen3-TTS LoRA fine-tuning](https://instavar.com/blog/ai-production-stack/LoRA_Finetuning_Qwen3_TTS_Custom_Voices)
- DeepWiki parameter reference (community-generated): a "Creative" preset (temperature 1.1, top_k 100, top_p 0.95, repetition penalty 1.1). For erratic output, lower to temperature 0.7 to 0.8 and top_k 30 to 40. — [DeepWiki: Qwen3-TTS generation parameters](https://deepwiki.com/QwenLM/Qwen3-TTS/8.3-generation-parameters-reference) (auto-generated docs; low confidence)
- qwen3-tts.cpp: the repetition penalty applies to codebook-0 generation only. Top-p is parsed by the CLI but not yet applied. — [predict-woo/qwen3-tts.cpp](https://github.com/predict-woo/qwen3-tts.cpp)

### Inferences
- Suggested sweep: temperature {0.6, 0.75, 0.85, 0.9} by top_k {30, 50}, over a fixed test set of about 20 assistant replies. Score with local Whisper WER (already in the stack) for stability and ECAPA similarity for identity, and listen for expressiveness.
- Temperature can also vary by utterance. A slightly higher temperature for chatty or emotional lines and a lower one for numbers, names and confirmations is a cheap form of "situation dependence."
- If the sub-talker (code predictor) temperature is set separately in qwen3-tts.cpp, it mostly affects fine acoustic detail. The prosody choice sits mainly in the talker's codebook-0 sampling. This is inferred from the architecture, not measured.

### Gaps
- No published WER-versus-temperature curve for Qwen3-TTS 0.6B. Whether qwen3-tts.cpp exposes separate talker and sub-talker temperatures is not stated in the README.

## Q5. Alternative local engines with explicit emotion control: do they run on an Intel iGPU/CPU without CUDA?

### Takeaway
None of the alternatives is a drop-in on Vulkan/Intel with published RTF evidence, except that **Chatterbox Turbo has an official NVIDIA GGML port with a Vulkan backend** (benchmarked only on an RTX 4090) and **Kyutai Pocket TTS runs about 6x real time on CPU** (no emotion control). IndexTTS2 has the best emotion control (separate emotion reference, 8-dim vector, text) but is a heavy PyTorch/CUDA-oriented stack. Orpheus 3B is too big for real time on this CPU. Every option is a **new dependency** needing the human's approval.

### Cited Findings
- **Chatterbox / Chatterbox Turbo (Resemble AI):** standard Chatterbox has `exaggeration` (default 0.5) and `cfg_weight` (default 0.5). For expressive speech, the advice is about 0.7+ exaggeration and about 0.3 cfg; higher exaggeration speeds up speech, and lower cfg slows it back down. Turbo ignores cfg_weight. — [third-party Chatterbox docs (mintlify)](https://www.mintlify.com/yocxy2/chatterboxyocxy/guides/configuration); [Replicate readme](https://replicate.com/thomcle/chatterbox-tts/readme). Turbo is 350M, English, with paralinguistic tags. — [HF card](https://huggingface.co/ResembleAI/chatterbox-turbo)
- **NVIDIA ACE Chatterbox GGML/llama.cpp port** (updated 2026-07-08): Turbo and Multilingual. Backends CUDA, Vulkan, D3D12, with no CPU backend listed. In this port, exaggeration is used only at voice-clone time (not at runtime) and is ignored for Turbo. Turbo on RTX 4090: Vulkan RTF 0.066 (15.2x real time), TTFA about 1.1 s in the 3D app; CUDA RTF 0.061. — [NVIDIA ACE programming guide](https://docs.nvidia.com/ace-for-games/chatterbox-tts/programming-guide-tts-chatterbox.html)
- Chatterbox on CPU: qualitative "supported but slower", with no RTF published. — [third-party docs](https://mintlify.com/yocxy2/chatterboxyocxy/models/chatterbox)
- **Kyutai Pocket TTS** (100M, January 2026; 5 more languages added in April): about 200 ms to first chunk and about 6x real time on a MacBook Air M4 CPU, using 2 cores, with cloning from a WAV file. No emotion control is documented. — [kyutai-labs/pocket-tts](https://github.com/kyutai-labs/pocket-tts); [kyutai.org/tts](https://kyutai.org/tts/)
- **IndexTTS2** (AAAI): autoregressive zero-shot TTS with timbre and emotion disentangled. Emotion comes from a separate reference audio (scaled by `emo_alpha`), an 8-dim `emo_vector`, or a natural-language description. It has explicit duration control. — [IndexTTS2 paper](https://arxiv.org/html/2506.21619v2); [PyPI indextts2-inference](https://pypi.org/project/indextts2-inference/)
- **CosyVoice 2 / Fun-CosyVoice3-0.5B-2512** (December 2025): instructions for emotion, speed, volume and dialect. Inline `[laughter]`, `[breath]`, `<strong>`. Claims "Bi-Streaming" latency "as low as 150ms" (hardware not stated). Docker and TensorRT-LLM paths are NVIDIA-only, and CPU or non-CUDA support is not stated. — [FunAudioLLM/CosyVoice](https://github.com/FunAudioLLM/CosyVoice); [CosyVoice2-0.5B card](https://huggingface.co/FunAudioLLM/CosyVoice2-0.5B)
- **Orpheus 3B** (Llama-3B backbone, SNAC codec): emotive tags. GGUF builds exist and there is an `orpheus-cpp` CPU path. One ONNX port says it "is not a CPU model": about 0.37 s per decode step on 12 cores, roughly 37 to 41x slower than real time. — [Orpheus README mirror](https://github.com/Mu-L/Orpheus-TTS); [OpenVoiceOS/phoonnx-orpheus](https://huggingface.co/OpenVoiceOS/phoonnx-orpheus)
- **Sesame CSM-1B** (Apache-2.0): a Llama backbone plus a small decoder producing Mimi codes. "CSM sounds best when provided with context": the example passes 4 prior turns (speaker id, text, audio) before the line to speak. The card is English-focused, documents no emotion control, and highlights CUDA-graph compilation. — [sesame/csm-1b](https://huggingface.co/sesame/csm-1b)

### Inferences
- **Most plausible alternative to try on this hardware:** Chatterbox Turbo via the NVIDIA GGML Vulkan port. It is the same kind of runtime as today's (GGML/Vulkan), has inline non-verbal tags, and at 350M parameters it is likely to beat the 0.6B Qwen speed on the Arc iGPU. But its exaggeration knob is unavailable for Turbo, its Vulkan support on Intel Arc/Mesa ANV is unverified, and it would replace the Qwen voice identities (re-cloning from the existing persona clips is possible). It is a new dependency, and its license and redistribution terms need checking.
- IndexTTS2 is the best fit for "emotion as a separate knob", but without CUDA, a GPT-style AR model plus an S2Mel diffusion stage plus BigVGAN is unlikely to reach real time on a 258V. Treat it as an offline tool, for example to render the emotional reference takes, not as the live voice.
- Orpheus 3B is out for live use on this CPU and iGPU. CSM-1B (about 1B backbone plus Mimi) is untested off CUDA. Pocket TTS is fast but trades expressiveness for speed.

### Gaps
- No RTF numbers found for Chatterbox, IndexTTS2, CosyVoice3, Zonos, Dia, StyleTTS2 or CSM on Intel Arc iGPUs or Intel CPUs. Not covered in depth for lack of budget: Zonos (emotion vectors), Dia (nonverbals, 1.6B), Kokoro (82M, fast, fixed voices, no emotion control), StyleTTS2. Their capability claims here come from background knowledge, not fetched sources, and should be verified before anyone relies on them.

## Q6. What makes synthetic conversational speech sound human beyond emotion?

### Takeaway
Conditioning on **conversation context** (prior turns as audio plus text) is the main idea behind CSM: "sounds best when provided with context." Qwen3-TTS ICL is structurally similar, since it continues from prior speech tokens. The rest is pacing variety, discourse markers and disfluencies in the text, and non-verbals where the engine supports them.

### Cited Findings
- CSM-1B: "CSM sounds best when provided with context." Its context is prior segments with speaker id, text and audio. — [sesame/csm-1b](https://huggingface.co/sesame/csm-1b)
- Qwen3-TTS: the backbone "integrates text features with preceding speech tokens", and ICL cloning "better preserves prosody". — [Qwen3-TTS Technical Report](https://arxiv.org/html/2601.15621)
- IndexTTS2 adds explicit duration control. Chatterbox's cfg_weight trades speed for deliberateness. — [IndexTTS2 paper](https://arxiv.org/html/2506.21619v2); [Replicate readme](https://replicate.com/thomcle/chatterbox-tts/readme)
- Non-verbal tags (laugh, chuckle, sigh, breath) exist in Chatterbox Turbo, Orpheus and CosyVoice 2/3, but not in Qwen3-TTS. — sources in Q3.

### Inferences
- A cheap "context conditioning" trick for Qwen3-TTS Base: use **her own previous utterance** (audio codes plus text) as the ICL prompt for the next sentence of the same reply. This keeps prosody continuous across chunks, unlike resetting to a static reference each time. Re-anchor to a bank take at turn starts so identity doesn't drift. Untested; the risk is gradual drift or accumulated artifacts.
- Human-sounding traits to put into the **text** (written by the assistant's model): varied sentence length, a short reaction token before content ("Oh, nice." / "Hm."), soft hedges in uncertain answers, contractions, and no list-like enumerations.
- Pacing variety: the 0.6B Base has no rate control. Rate could be varied after synthesis with a high-quality time-stretch at ±5 to 8% (for example, slower for apologies or bad news, faster for confirmations), plus pause insertion between sentences and chunks. That needs a time-stretch library (possibly a new dependency) or a native one if one already exists.

### Gaps
- No quantitative evidence found on how much disfluencies or breath insertion improve MOS for LLM-TTS assistants.

## Synthesis: options ranked by effort and cost (for the report writer)

All of this is inference built on the findings above. The numbering runs from lowest to highest effort.

1. **Raise temperature from 0.6 toward the 0.85 to 0.9 default** (top_k 30 to 50), possibly per utterance type. Effort: a config change plus a Whisper-WER/ECAPA sweep. No new dependencies. Risk: more word errors and babble at the top of the range. ([official defaults](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice/blob/main/generation_config.json), [tuning advice](https://medium.com/data-science-collective/high-quality-long-form-tts-with-qwen3-open-weight-models-cdd6e3d00df0))
2. **Use in-context cloning (`--ref-text` / precomputed `--ref-code`) instead of the x-vector only**, if not already. Effort: small. Cost: longer prefill and maybe slightly later first audio. ([report](https://arxiv.org/html/2601.15621), [qwen3-tts.cpp](https://github.com/predict-woo/qwen3-tts.cpp))
3. **Speakable text**: have the assistant's prompt ask for short sentences, interjections, real questions and no markup. A/B test ellipses and dashes by ear. Effort: prompt work. No dependencies.
4. **Per-persona emotion bank** (4 to 8 VoiceDesign 1.7B takes per persona, rendered offline, identity checked with ECAPA, codes precomputed), with the take chosen per utterance from a mood tag the assistant's model emits. Effort: moderate (offline generation for 20 personas, about 100 to 160 clips, plus selection logic and tests). No new runtime dependency: VoiceDesign was already used offline.
5. **Chain her previous utterance as the ICL prompt** within a reply for continuity, plus post-synthesis pause and tempo shaping. Effort: moderate. Time-stretching may need a dependency.
6. **Instruct on a cloned voice** (Base embedding to 1.7B CustomVoice, Ronacher/WDELTA): port CustomVoice into qwen3-tts.cpp or run Python `qwen-tts`. Effort: high. New model and maybe new dependencies. Very likely slower than real time on the Arc 140V at 1.7B (unmeasured). The emotion effect on clones is "less reliable" than on built-in speakers. ([Ronacher](https://lucumr.pocoo.org/2026/10/29/qwen3-custom-voices/), [WDELTA](https://dev.to/gabrielemastrapasqua/extending-qwen3-tts-clone-voices-once-reuse-everywhere-pure-c-271o))
7. **Switch engines** (Chatterbox Turbo via GGML Vulkan for tags; IndexTTS2 or CosyVoice3 for explicit emotion). Effort: high. New dependencies. Intel iGPU performance unproven. Loses the current voice identities unless re-cloned.
