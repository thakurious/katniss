# LLM-side techniques for natural, varied, situation-aware speech in a voice agent

Scope: what the language-model side (prompting, architecture, memory, generation settings) can do to make a voice
agent sound human. The context is a Claude Sonnet brain run through `claude -p` (stream-json, MCP tools, about 1.5 s
per round trip) plus a local, model-free acknowledgement that currently repeats ("On it."). Research date: 2026-11-28.

## 1. How production voice agents handle the first acknowledgement / filler while the LLM thinks

### Takeaway
No major framework solves this for you. The patterns in use are: (a) the main LLM writes a short inline "preamble" before
its tool call, streamed to TTS as soon as the tokens arrive; (b) a deterministic filler, a random pick from a list, fired
on end-of-turn or tool-start events, usually with **no** anti-repetition; (c) a small fast "talker" model that speaks
right away while a big "reasoner" works (research systems). Prompt-only preambles are reported as unreliable, and
deterministic fillers are reported as repetitive. The usual design combines a fast local ack with an inline preamble and
guards against the two talking over each other.

### Cited Findings
**Inline preambles from the main model (OpenAI Realtime, Pipecat, Stream)**
- OpenAI's prompting guide for gpt-realtime-1.5 says: "Before any tool call, say one short line like 'I'm checking that now.' Then call the tool immediately." It also says "Fillers must not imply success or failure." — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting.md)
- For gpt-realtime-2 the guidance is that a preamble is "one short sentence", that phrases such as "Let me think..." and "Hmm..." should be avoided, and that preambles are short spoken updates, not hidden chain-of-thought. — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting.md)
- protoVoice (an open-source Pipecat-based agent) has the main LLM write the acknowledgement inline before the tool call; Pipecat's OpenAI LLM service streams those tokens to TTS before the function runs. An earlier design made a separate LLM call per tool dispatch and was dropped. Its preamble rules: the preamble "must NOT" include "a fact, name, number, date, or detail from the answer", restate the question, or claim results. — [protoVoice: Natural-Sounding Fillers](https://protolabsai.github.io/protoVoice/explanation/natural-fillers.html)
- protoVoice sets preamble length by verbosity: silent (none), brief (2–4 words), narrated (4–8 words), chatty (up to 12). It sorts tools into FAST < 500 ms, MEDIUM 0.5–3 s and SLOW ≥ 3 s, and narrates progress only for SLOW tools, because "progress can't be inline": the LLM is blocked waiting on its own tool. — [protoVoice](https://protolabsai.github.io/protoVoice/explanation/natural-fillers.html)
- protoVoice fires a micro-ack (mm, mhm, hm, okay) about 500 ms after the user stops speaking, only if no bot audio has started, and cancels it when the bot speaks. — [protoVoice](https://protolabsai.github.io/protoVoice/explanation/natural-fillers.html)
- protoVoice lists these pitfalls: a parallel filler generator can finish *after* the answer ("It's 72 degrees... [3s pause] ...let me check the weather"); fillers injected into LLM history get echoed back (mitigated with `append_to_context=False`); prosody tags get read aloud by TTS backends that don't support them. — [protoVoice](https://protolabsai.github.io/protoVoice/explanation/natural-fillers.html)
- Stream's "speculative tool calling" post prompts the model to emit `<speech>...</speech><tool>...</tool>`. It prefers XML over JSON so the speech can be streamed to TTS before the output is complete. It estimates that speech-first prompting costs about 20–50 tokens of latency and that a filler buys about 1.5–2 s of perceived responsiveness. In parallel it runs a predicted read-only tool speculatively. Stage numbers it cites: ASR ~300 ms, tool decision 200–1000 ms, tool 100–2000 ms, TTS 250–300 ms; fast router ~50–100 ms vs main LLM ~500 ms+. — [Stream blog](https://getstream.io/blog/speculative-tool-calling-voice/)

**Deterministic fillers (LiveKit, NVIDIA Pipecat examples)**
- LiveKit Agents does not, by default, enforce speech before a tool call. Community answers recommend calling `session.say()` or `generate_reply()` inside the tool. A developer rejected `session.say()` because it adds a TTS round trip, can double-speak if the model already spoke, and "produces the same phrase every time". The tool can also run before the speech, or interrupt it after the first word. A community member pointed to LiveKit's async tool calling as the ongoing work. There is no configurable pre-tool-speech flag. — [LiveKit forum: pre-tool-call speech](https://community.livekit.io/t/we-need-to-talk-about-pre-tool-call-speech/1152)
- NVIDIA's Pipecat `AcknowledgmentProcessor` speaks a uniformly random choice from a `filler_words` list on each `UserStoppedSpeakingFrame`, with probability `filler_probability` (default 0.5). It has no anti-repetition and no latency check: it fires whether the LLM is slow or not. — [nvidia_pipecat acknowledgment.py](https://huggingface.co/spaces/nvidia/voice-agent-examples/blob/main/src/nvidia_pipecat/processors/acknowledgment.py)
- A Retell community thread reports that fillers can play *after* the custom tool completes instead of during it, and another reports that the LLM spoke the raw JSON tool payload before "talk while waiting" kicked in. These are community reports, not official docs. — [Retell community](https://community.retellai.com/t/latency-status-fillers-executing-after-custom-tool-completion-instead-of-during-execution/3162.md), [Retell community](https://community.retellai.com/t/llm-speaks-json-tool-payload-aloud-before-talk-while-waiting-activates/2366)

**Small fast "talker" + big "reasoner"**
- ConvFill ("Thinking While Speaking", arXiv 2511.07397, v3 July 2026): a small talker model (135M–1.7B) answers immediately while a larger reasoner thinks, and the reasoner's streamed knowledge is blended into the talker's ongoing speech. It is trained on 290,571 synthetic examples, and its accuracy is within 6.3% of the frontier reasoner. In a user study (n=18, on an Apple M2) it was ranked on par with frontier models and rated significantly more responsive. It **requires fine-tuning the small model**. — [arXiv 2511.07397](https://arxiv.org/abs/2511.07397)
- A CUI '25 study of LLM-powered virtual agents found that natural conversational fillers (verbal and gestural) improved perceived response time, especially at high delay, and that latency above 4 s degrades quality of experience. — [arXiv 2507.22352](https://arxiv.org/abs/2507.22352)

**Latency targets**
- Retell budgets about 850 ms per turn (300 ms STT + 400 ms LLM + 150 ms TTS) and says to judge latency at P90/P99, not the mean. — [Retell latency explainer](https://www.retellai.com/learn/understanding-voice-ai-latency-and-its-impact-on-call-experience)
- In a single, anecdotal Retell support thread, raising "Response Eagerness" to 0.9 cut header latency from about 3.3–3.5 s to about 1.3–1.5 s. — [Retell community](https://community.retellai.com/t/performance-related-configurations-and-noticeable-latency-during-live-calls/747)

**Local small-model speed (for a model-generated ack)**
- I found no reliable llama.cpp CPU time-to-first-token figure for a 0.5B model. The nearest figures (oMLX on Apple silicon, not llama.cpp): Qwen2.5-0.5B-Instruct with 1k context, about 381 ms TTFT and about 232 tok/s on an M4, and about 3 s TTFT with 4k context on an M1. TTFT is dominated by prompt length. — [oMLX community benchmark](https://omlx.ai/benchmarks/chh0ulpw)

**What `claude -p` can and cannot do**
- The Claude Code CLI exposes `--model` (aliases `sonnet`, `opus`, `haiku`, `fable`), `--effort` (`low`…`max`), `--fallback-model`, `--append-system-prompt[-file]`, `--include-partial-messages` (streaming partial events with `--output-format stream-json`), `--input-format stream-json` and `--max-turns`. The CLI reference lists **no temperature / top_p / penalty flag**. — [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference)

### Inferences
- With ~1.5 s per Sonnet round trip, the local model-free ack is the right first layer. Its fault is a **choice** problem (one keyword → one phrase), not a reason to add a model. Fixes, cheapest first:
  1. **Large situational pools plus a no-repeat window.** Key the pool on (intent class × situation) rather than on the keyword alone. Situation can be: first turn of the day vs follow-up, quick read vs slow multi-tool job vs outside action that needs a preview, a repeat request, an error last turn, late in a long session, and the user's register (terse vs chatty, from transcript length and words). Keep 8–20 variants per cell. Pick with an LRU / "not in the last N spoken" rule (N≈5–10 across all cells), weighted random among the rest.
  2. **Silence and micro-acks are options too.** People don't say "On it" before every answer. If the expected op is fast (local read, timer), say nothing or a micro-ack ("mm", "okay"). Use a full sentence only when the expected wait is over ~1 s (the 500 ms micro-ack and FAST/MEDIUM/SLOW tiers above give working thresholds).
  3. **Slot filling from what was heard, with no facts from the answer.** Echo the object: "Pulling up your Jira tickets", "Checking Slack for Pia", "Let's see what's on today". This alone makes acks feel situation-aware, and it keeps the protoVoice/OpenAI rule of never implying success or results.
  4. **Have Sonnet write the pools offline, not per turn.** Once (or once a week), one `claude -p` call asks Sonnet, in her persona, for varied acknowledgement lines per (intent × situation) cell. It uses the Verbalized Sampling prompt (§4) to avoid typical-only lines, and the results are stored as data. That gives model-quality variety at zero per-turn latency and about one subscription call per refresh.
  5. **Optional local generator**, only if pools still feel canned. A ≤1.5B instruct model on the existing llama.cpp/Arc worker with a very short prompt (<200 tokens: persona line, the user's sentence, the last 5 acks to avoid) and a hard limit of about 8 words. Constrain output with a grammar or by re-ranking 3–4 pool candidates instead of free generation, so it cannot invent facts. Budget: it must start speaking within ~300–500 ms of end of speech, or fall back to the pool. Not verified on this machine (see Gaps).
- **A Haiku ack through `claude -p` will not help latency.** It is another CLI process and full round trip (likely ≥1 s, close to the Sonnet preamble it is meant to beat), and it costs subscription calls on every turn. Use Haiku/Sonnet offline for pool generation instead.
- **Avoid double-talk between the local ack and Sonnet's preamble.** Tell the model what was already said, e.g. append "(You already said aloud: 'Checking Slack for Pia.')" to the user turn, and instruct it not to repeat an acknowledgement and to go straight to the tool or the answer. Or suppress the model's preamble in the daemon when one was already spoken within the last ~2 s. Keep fillers out of the model's context only if they are not referred to; otherwise mark them clearly, as protoVoice warns about echoing.
- **Use `--include-partial-messages` so the model's first spoken sentence reaches TTS at its first sentence boundary,** not at the end of the turn. A clear text sentinel (the existing `---` line, or an XML-ish `<say>` tag as in Stream's design) lets the daemon cut speech from screen detail while streaming.
- **For SLOW tool batches (>3 s), the daemon should speak progress lines** from the same pools ("Still going through the threads", "Nearly there"), because the model cannot speak while blocked on its tool.

### Gaps
- No primary-source latency figures for the first acknowledgement in Vapi, Bland, ElevenLabs Agents, ChatGPT Advanced Voice or Sesame; their filler mechanics are not publicly documented in detail. Vapi's docs mention "Background messages" without detail.
- Hume EVI status: a search snippet of Hume's EVI overview says Hume is sunsetting the TTS and EVI APIs, with access ending 13 November 2026. I could not open the page to confirm. Treat EVI as **likely discontinued**, but its prompting ideas still apply. — [Hume EVI overview](https://dev.hume.ai/docs/speech-to-speech-evi/overview)
- No measured TTFT for a 0.5–1.5B model on this machine's Arc 140V / Lunar Lake CPU; run `llama-bench` plus a TTFT test with the real ~150-token prompt.
- How long a cold or warm `claude -p --model haiku` round trip takes was not measured.

## 2. Prompting practices that produce a natural spoken style

### Takeaway
Vendors agree on the basics: a short persona and tone section, a hard length budget (1–3 sentences), an explicit variety
rule, and sample phrases labelled as inspiration, not scripts (models copy samples closely). Add rules that adapt to the
user ("crisp callers → shorter turns"), plus spoken normalization (numbers, no markdown). Rules phrased as what to do
work better than lists of things not to do. Rate-limit expressive features ("laugh at most one turn in four").

### Cited Findings
- OpenAI: "the model strongly closely follows sample phrases", so samples get copied. The fix is a **Variety** section: "Do not repeat the same sentence twice. Vary your responses so they don't sound robotic." Sample phrases are framed as: "Below are sample examples that you should use for inspiration. DO NOT ALWAYS USE THESE EXAMPLES, VARY YOUR RESPONSES." — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting.md); [OpenAI Realtime prompting guide (cookbook)](https://developers.openai.com/cookbook/examples/realtime_prompting_guide)
- OpenAI's recommended skeleton has these sections: Role & Objective, Personality & Tone, Context, Reference Pronunciations, Tools (incl. preambles), Instructions/Rules, Conversation Flow, Safety & Escalation. Example tone line: "Warm, concise, confident, never fawning." Length: "2–3 sentences per turn". For gpt-realtime-2 it is "1-2 short sentences" for direct answers, and "one step at a time" when troubleshooting. — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting.md)
- OpenAI's guidance for gpt-realtime-2 is to start with a minimal prompt and add instructions only for behaviours that fail in testing. — [OpenAI voice prompting (search summary)](https://developers.openai.com/api/docs/guides/realtime-models-prompting)
- ElevenLabs (product now "ElevenAgents"): keep tone in **one** `# Personality`/`# Tone` section and don't repeat tone guidance elsewhere. Use concise, conditional instructions ("If the user is frustrated, acknowledge their concerns before proceeding"; "Adapt technical depth based on customer responses"), a sentence budget ("2-3 sentences unless troubleshooting requires more detail") and a `# Guardrails` heading for must-follow rules. Have the LLM write numbers and symbols as words (zero added latency, sometimes wrong), or normalize after generation (more reliable, slight latency). — [ElevenLabs prompting guide](https://elevenlabs.io/docs/eleven-agents/best-practices/prompting-guide)
- Vapi's voice prompting guide gives concrete human-sounding rules:
  - Disfluency: "Use fillers naturally: um, uh, like, so, well, okay so", plus occasional self-correction and trailing off, with a target of about 2–4 disfluencies per turn for casual personas. More clinical personas should favour "let me see" and "one moment" over "uh/like".
  - Tone matching: "Crisp callers → fewer fillers, shorter turns, move faster. Chatty callers → lean in, riff a little more. Confused callers → slow down, use shorter sentences, confirm more."
  - Rate limits: "Laugh on at most one turn in every four or five", "Never open two consecutive turns with a laugh", and the same limit for exclamation marks and reaction sounds ("Sprinkle, don't pour").
  - Rapport kept to 1–2 turns, and dropped if the user doesn't engage ("You're reading energy, not running a script").
  - Lists: "offer two and ask if they want to hear more."
  - Punctuation (commas, periods) to drive TTS prosody.
  — [Vapi Voice AI Prompting Guide](https://docs.vapi.ai/prompting_guide)
- Anthropic's general prompting guidance: say what to do rather than what not to do (its example of weaker phrasing is "Do not use markdown in your response"). The style of the prompt itself (less markdown in the prompt) shifts the style of the output. — [Claude prompting best practices](https://platform.claude.com/en/docs/build-with-claude/prompt-engineering/claude-prompting-best-practices) (from search snippet). I found no Anthropic document specifically on voice output.
- LiveKit recommends modality-aware instructions, so voice formatting rules apply only to spoken turns when the same agent also serves text. — [LiveKit prompting](https://docs.livekit.io/agents/start/prompting) (from search snippet)
- Hume EVI: prompts must be written for voice, not text. "Expressive prompting" tells the LLM how to interpret and respond to expression measures (e.g. explain more deeply when the user expresses doubt or confusion). Larger, slower models are easier to prompt (a speed/quality trade-off). — [Hume EVI prompting](https://dev.hume.ai/docs/speech-to-speech-evi/guides/prompting) (search snippet), [Hume EVI FAQ](https://dev.hume.ai/docs/speech-to-speech-evi/faq)
- Sesame defines "voice presence" as four parts: emotional intelligence ("reading and responding to emotional contexts"), conversational dynamics ("natural timing, pauses, interruptions and emphasis"), contextual awareness ("adjusting tone and style to match the situation") and a consistent personality ("maintaining a coherent, reliable and appropriate presence"). — [Sesame research, Feb 2025](https://sesame.com/research)

### Inferences
- For Katniss the current prompt has the structure (preamble sentence, 1–3 sentence reply, `---` detail) but probably lacks: (a) a Variety rule, (b) sample lines framed "for inspiration, vary them", (c) adaptation rules keyed to the person's register and urgency, (d) "react to the content first" (one short, specific reaction to what was found before the facts, e.g. "Ooh, that one's overdue."), (e) rate limits on expressive moves, and (f) the list of recent spoken lines (see §4).
- Write sample lines as **contrasting pairs per situation** (good news / nothing found / error / risky action needing a preview / repeat request), not one generic example. That shows range instead of a template to copy.
- Ban only the handful of stock phrases actually observed in her transcripts ("On it", "Great question", "Certainly!", "I'd be happy to"), and give the replacement behaviour in the same rule ("open with a reaction to the content or with the answer itself"), per Anthropic's "say what to do" guidance.
- Disfluency is a persona choice. Vapi's 2–4 per turn suits a phone-sales persona. A work assistant on a laptop probably wants rare, light markers ("so", "okay", "right", "hm, nothing yet") rather than stammers. Excess disfluency will read as fake.
- "She speaks as herself" (the project rule) fits OpenAI's and ElevenLabs' advice to keep persona and tone in one place. Put the voice style in its own appended file (`--append-system-prompt-file`) so it can be iterated without touching tool texts.

### Gaps
- OpenAI's GPT-Live prompting guide (separate page) was not read.
- Could not retrieve Hume's verbatim example prompt blocks (pages render without the examples).
- No controlled study found comparing few-shot examples with rules for spoken naturalness; vendor guidance only.

## 3. Making tone and emotion follow the situation

### Takeaway
There are two production patterns. (1) The LLM emits a style signal alongside the text: inline audio tags ([sighs],
[excited]) for tag-aware TTS, or a separate natural-language "instructions" field for steerable TTS. (2) The user's
emotional state is measured (prosody model or text cues), turned into text and fed to the LLM, which is prompted on how to
respond. For a text-in/TTS-out stack, the practical option is a small, closed set of style tags chosen by the model at
the start of each spoken segment. The daemon parses them and maps each to TTS parameters or an instruction string, and
strips them before speech.

### Cited Findings
- ElevenLabs Eleven v3 (now GA) and v4 replace SSML with inline "Audio Tags", lowercase bracketed cues such as [laughs], [gasps], [excited], [worried], [sighs] that the model reads as performance direction rather than words; tags can be combined. — [ElevenLabs v3 audio tags blog](https://elevenlabs.io/blog/v3-audiotags); [help article](https://help.elevenlabs.io/hc/en-us/articles/35869142561297-How-do-audio-tags-work-with-Eleven-v3)
- A community n8n workflow uses Claude Sonnet 4.5 as an "Audio Tagger Agent" that inserts v3 tags into text before TTS. This is a community template, and I found no official doc on ElevenLabs Agents emitting tags themselves. — [n8n template 12425](https://n8n.io/workflows/12425)
- OpenAI's `gpt-4o-mini-tts` takes a separate `instructions` parameter ("Speak in a cheerful and positive tone.") controlling accent, emotional range, intonation, speed, tone and whispering. The current snapshot is gpt-4o-mini-tts-2025-12-15. — [OpenAI TTS guide](https://developers.openai.com/api/docs/guides/text-to-speech); [model page](https://developers.openai.com/api/docs/models/gpt-4o-mini-tts.md)
- OpenAI shows realtime models following mid-response emotion changes ("Start your response very happy… Midway, change to sad…"), and suppressing artifacts with "Do not include any sound effects or onomatopoeic expressions". — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting.md)
- Hume EVI's pipeline: transcribe the user, extract prosody "expression measures" (48 expressions, as confidence scores that humans would perceive that expression), convert them to text and send them with the transcript to the supplemental LLM. EVI's speech model then sets delivery from the content. Prosody measures are more stable at sentence level than word level. — [Hume EVI FAQ](https://dev.hume.ai/docs/speech-to-speech-evi/faq) (search snippets); EVI is reportedly being sunset (see §1 Gaps).
- protoVoice sends prosody tags and pauses to Fish Audio, but plain text to Kokoro/OpenAI TTS with a `ProsodyTextFilter` that strips stray tags, because otherwise backends speak the brackets. — [protoVoice](https://protolabsai.github.io/protoVoice/explanation/natural-fillers.html)
- ElevenLabs suggests conditional emotional handling in the prompt ("If the user is frustrated, acknowledge their concerns before proceeding"). Vapi suggests matching the caller's energy (crisp / chatty / confused). — [ElevenLabs](https://elevenlabs.io/docs/eleven-agents/best-practices/prompting-guide), [Vapi](https://docs.vapi.ai/prompting_guide)
- Sesame's own CMOS test: without context, listeners split 50:50 between CSM and human recordings. Given the previous 90 s of conversation, they consistently preferred the human. So the remaining gap is **contextually appropriate prosody**, not raw naturalness. — [Sesame research](https://sesame.com/research)

### Inferences
- Suggested contract for Katniss: the spoken part starts with one tag from a closed set, e.g. `[calm]`, `[warm]`, `[pleased]`, `[brisk]`, `[concerned]`, `[apologetic]`, `[playful]`, `[gentle]`, optionally re-tagged per sentence. The daemon validates it (unknown → default), maps it to the TTS's control (instruction text, speed, pitch or a reference clip per style) and strips it before synthesis and before the transcript is stored. A closed set keeps it testable with the fake model (golden transcripts), and it adds only ~2 tokens of latency.
- Give the model situation → style guidance as short conditionals, not a table to copy. For example: deadline close or many errors → brisk, no small talk; bad news (failed CI, missed meeting) → concerned, lead with the fact then the next step; late evening → gentler and shorter; a success after a long job → pleased, a one-word reaction.
- User-state signals the daemon already has can be put into the turn as a compact line, the way Hume turns expression measures into text. Examples: `[context: 3rd retry of the same request; user sounds terse; 4 min to next meeting; 21:40]`. Text cues need no new model: utterance length, words like "quick", "just", "ugh", repetition of the same request, and time of day. Audio prosody (speech rate, loudness from the existing whisper pipeline) would be a later step.
- The local ack should follow the same style signal. Pick the pool cell by the detected user state (terse → shortest acks or silence; repeat request → "Trying that again").

### Gaps
- Not verified in this pass: which control the local TTS (Qwen3-TTS) exposes for per-utterance style (instruction text, speaker reference or nothing). This decides how rich the tag set can usefully be. It belongs to the TTS-side research.
- No source found evaluating how accurately LLMs choose emotion tags for TTS, or how consistently.

## 4. Generation settings and anti-repetition

### Takeaway
Through `claude -p` there is no temperature or penalty control, so variety must come from the prompt and the context.
Use a "recently said" list, explicit variety rules, rotating examples, and Verbalized Sampling for any offline pool
generation. Variety should be bounded: vary the wording, keep the persona, facts and required terms fixed.

### Cited Findings
- The Claude Code CLI reference lists no temperature/top-p/frequency-penalty flags; the levers available are `--model`, `--effort` and the system prompt (`--append-system-prompt-file`). Sampling parameters are Messages API features, which need an API key, and this setup uses none. — [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference)
- Verbalized Sampling (Zhang et al., arXiv 2510.01171, ICML 2026): mode collapse after alignment comes largely from "typicality bias" in preference data. Asking the model to "generate a set of five possible responses, each within a separate <response> tag", each with a `<text>` and a numeric `<probability>`, and to "sample at random from the [full distribution / tails of the distribution]" (variant: each probability < 0.10) increases creative-writing diversity 1.6–2.1× over direct prompting, without hurting factual accuracy or safety. It works by prompting alone (tested on Claude 3.7 Sonnet and Claude 4 Sonnet), is orthogonal to temperature, and more capable models gain more. In dialogue simulation it brought lexical and semantic diversity closer to human levels. — [arXiv 2510.01171](https://arxiv.org/html/2510.01171v2)
- OpenAI: an explicit variety rule ("Do not repeat the same sentence twice") plus "use for inspiration, vary" on samples is their remedy for robotic repetition; the guide also suggests synonyms and alternate sentence structures while keeping required terms. — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting.md); [eWeek summary](https://www.eweek.com/news/openai-realtime-prompting-tips/)
- protoVoice notes that fillers placed into LLM history get echoed back, causing repeated words. — [protoVoice](https://protolabsai.github.io/protoVoice/explanation/natural-fillers.html)
- NVIDIA's reference filler processor picks uniformly at random with no anti-repetition (consecutive repeats possible). That is the baseline to beat. — [nvidia_pipecat](https://huggingface.co/spaces/nvidia/voice-agent-examples/blob/main/src/nvidia_pipecat/processors/acknowledgment.py)
- Vapi rate-limits expressive features per turn window (laugh ≤ 1 in 4–5 turns, never two consecutive openings with a laugh). — [Vapi](https://docs.vapi.ai/prompting_guide)

### Inferences
- **A "recently said" block for Sonnet.** Because the process is long-lived, earlier replies are already in context, but the model's own openings still converge. Each turn, add a compact line with the last ~6 spoken *openings* (first 3–5 words of each preamble and reply, plus the local acks), e.g. "You recently opened with: 'Okay, so…', 'Found it.', 'Checking Slack…'. Open differently this time." This is cheap (~40 tokens) and targets exactly the repetitive part.
- **Daemon-side check, model-free.** Compute the n-gram overlap (e.g. first-4-word match or 3-gram Jaccard) of a new spoken sentence against the last N. For local acks, re-draw on a match. For the model's reply you cannot re-roll without another 1.5 s round trip, so only log it as a metric, and adjust the prompt if it recurs.
- **Rotating examples.** Keep a larger bank of sample lines and rotate which 3–4 appear in the prompt per session or day, so the model doesn't anchor on fixed samples (OpenAI's "samples get copied" finding). With one long-lived process, rotate per conversation start, because a mid-session system prompt change needs a new process or `--system-prompt-snapshot off` on resume.
- **How much variation.** Openings, acknowledgements, reactions and sign-offs should vary. Names, numbers, confirmations of outside actions, error codes and safety previews should stay stable and plain. A reasonable target: no exact repeat of an opening within ~10 turns, no exact repeat of a local ack within ~5, and a consistent persona voice.
- **`--effort low`** for the conversation process likely helps latency more than it hurts style for short spoken replies. Needs a local A/B, not verified.

### Gaps
- No published data on the "right" amount of lexical variety for an assistant persona; only the vendor heuristics above.
- No source found on whether Sonnet's reply diversity changes with `--effort` level.

## 5. Evaluating human-likeness cheaply

### Takeaway
Combine a model-free repetition metric computed from logs, a small LLM-as-judge rubric run in batches over saved
transcripts (one call scores many replies), and occasional quick human A/B listens. The research rubrics split
"naturalness" into a few sub-scores (natural as something a person would say, appropriate to context, concise, varied)
with binary or 1–5 items, and judge agreement with humans can be substantial.

### Cited Findings
- Sesame's CMOS method: raters compare model and human audio with and without the prior 90 s of context (80 paid raters × ~15 examples on Expresso). Context-free tests were saturated; context revealed the gap. — [Sesame research](https://sesame.com/research)
- Audio MultiChallenge scores each rubric item as JSON with an explanation and a boolean pass/fail. — [arXiv 2512.14865](https://arxiv.org/pdf/2512.14865) (from search snippet)
- EchoChat uses a judge with two independent 1–5 Likert scores, content and audio (audio = intelligibility, vocal appropriateness, naturalness). — [arXiv 2610.04826](https://arxiv.org/pdf/2610.04826) (from search snippet)
- SD-Eval asks an LLM judge to rate naturalness, coherence, engagingness and groundedness, 1–10. — [arXiv 2406.13340](https://arxiv.org/pdf/2406.13340) (snippet)
- One dialogue benchmark defines naturalness as whether a response "sounds like something a real person would naturally say in a conversational setting", and reports judge-human agreement κ = 0.70. — [Dialogue SWE-Bench, arXiv 2606.13995](https://arxiv.org/pdf/2606.13995) (snippet)
- GSRM (2026) splits speech naturalness into acoustic sub-metrics plus an overall human-likeness score, with feature-grounded chain-of-thought. — [arXiv 2602.13891](https://www.arxiv.org/pdf/2602.13891) (snippet)

### Inferences
- **Free metrics from logs.** distinct-1/2 over openings, the share of turns whose first 3 words match one of the previous 10, the most frequent openings (top-5 share), the share of turns with an ack, and the mean spoken length. Track them per day in the daemon. No model calls.
- **Batched judge.** Once per evaluation run, one `claude -p` call reads ~30–50 recent (user utterance, spoken reply, situation) triples and returns per-item booleans: sounds like a person, reacts to the content, fits the situation's urgency and mood, says no stock phrase, stays within the length budget, and implies no result before it is known (for acks). That costs 1–2 calls per evaluation, not one per reply. It fits the project's "few calls" rule, but per CLAUDE.md it must never run in tests, which use the fake server and recorded verdicts.
- **Human check.** A blind A/B of old vs new prompt on 10–20 replayed situations, rated by the person (CMOS-style "which sounds more like a person here?"), with the prior turn shown for context, as in Sesame's finding that context is where gaps show.
- **Regression tests (no LLM).** Golden transcripts with the fake model, asserting the ack selector never repeats within N, that tags are from the closed set and stripped, and that pool cells exist for every intent × situation.

### Gaps
- No standard repetition metric specific to voice agents was found; distinct-n is a general dialogue metric, recommended here without a voice-specific source.
- No published cost or accuracy data for batched (many-items-per-call) judging compared with per-item judging.
