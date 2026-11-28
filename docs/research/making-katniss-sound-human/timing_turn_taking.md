# Timing and turn-taking for a human-feeling voice assistant

Scope: timing rules and turn-taking behaviour for Katniss (push-to-talk now, wake word and hands-free later). Flow under review: key release, then whisper (~0.7 s), then a fixed local acknowledgement, then 1–4 LLM round trips (~1.5 s each) with one short spoken line before each batch of tool calls, then the answer. Local TTS takes ~1 s to first audio. "Still on it" plays after 4 s. At most one step line every ~3 s. Pressing the key again stops her (barge-in).

Classic work (Stivers 2009, Heldner & Edlund 2010, Schegloff 2000, Levinson & Torreira 2015) is older and still the reference baseline. Agent studies are 2019–2026.

## 1. What gaps between turns do humans expect, when does silence feel broken, and how does delay change how people see an agent?

### Takeaway
Humans aim for about 200 ms between turns: the most common value is 100–200 ms, and the mean is 0–470 ms depending on the language. Listeners start reading a silence as meaningful (reluctance, a "no", trouble) at about 600–700 ms. For LLM agents, 1.5 s is tolerated, 4 s clearly hurts, and 6.5 s is the least liked. Fillers soften medium and long waits, but they do not cancel the damage from the delay itself.

### Cited Findings
- Stivers et al. (2009, PNAS 106(26):10587–10592) studied 10 languages. All of them avoid overlap and minimise silence between turns. Each language's average gap lies within about 250 ms of the cross-language mean. — [PubMed](https://pubmed.ncbi.nlm.nih.gov/19553212/)
- Popular write-ups report the average gap as "around 200 milliseconds". — [Scientific American](https://www.scientificamerican.com/article/let-s-talk/)
- Levinson & Torreira (2015) review, all figures in the [PMC full text](https://pmc.ncbi.nlm.nih.gov/articles/PMC4464110):
  - "the gaps between turns average around 200 ms".
  - English mean floor-transfer offset in Stivers et al.: 236 ms. Across languages the mean runs from Dutch at −78 ms (de Ruiter et al.) to Danish at 468 ms. Modes for polar questions are 0–200 ms.
  - Heldner & Edlund (2010) corpora: the mode is about 200 ms; about 60% of transitions are gaps and 40% overlaps; 70–82% of transitions are under 500 ms; 51–55% are under 200 ms.
  - Telephone calls between friends (Brady 1968): mean gaps 345–456 ms, medians 264–347 ms.
  - A gap or overlap under about 120 ms is not perceived as a gap or overlap at all (Heldner 2011). Conversation analysts put perceived "no gap" at about 150–250 ms.
  - Gaps of 700 ms or more are "associated with dispreferred actions" (Kendrick & Torreira). In experiments, gaps of 600 ms or more "generate inferences of this unwelcome kind" (Roberts et al. 2011). Gaps above about 300 ms already reduce unqualified acceptances.
  - Humans meet the 200 ms norm by prediction. Saying a single word takes about 600 ms to plan and a sentence about 1500 ms, so listeners start planning their reply about halfway through the other person's turn (about 1200 ms before its end; speech-act prediction within the first 400 ms).
  - Pauses inside one speaker's turn run about 140 ms (about 25%) longer than gaps between speakers.
- Jacoby et al. (2024): English turn transitions average about 239 ms. Clark (1996): gaps over about 200 ms tend to be read as hesitation. Arapakis et al. (2021): tolerance for mobile search collapses beyond 7–10 s. — cited in [Wait for It, arXiv 2610.23336](https://arxiv.org/html/2610.23336)
- Maslych et al. (CUI '25), LLM virtual agents in VR, 54 participants, delays of 1.5 / 4.0 / 6.5 s crossed with no filler / artificial (spinner plus sound) / natural (gesture plus spoken filler). — [arXiv 2507.22352](https://arxiv.org/html/2507.22352)
  - Delay had a large effect on perceived response time (ηp² = .422) and significantly worsened engagement, impression, competence and willingness to interact again.
  - The 1.5 s agent was the favourite of 57% of participants; the 6.5 s agent was the least favourite of 61%.
  - Natural fillers improved perceived response time at 4.0 s (p < .01) and 6.5 s (p < .0001), but not at 1.5 s.
  - Artificial indicators (spinner plus processing sound) made no significant difference on any measure.
- Social robot running an LLM, mean response latency 1.35 s: the cumulative delay reduced spontaneity and hurt perceived naturalness. — [arXiv 2503.15496](https://arxiv.org/pdf/2503.15496)
- Industry targets cluster at about 800 ms from the user's last word to the agent's first audio, or under about 300 ms to first audio. These are vendor blog claims, not peer-reviewed. A claimed "2025 Stanford study" (700 ms, 73% higher satisfaction) could not be verified. — [Callin.io](https://callin.io/blogs/reduce-perceived-latency-in-ai-voice-agents), [Famulor](https://www.famulor.io/blog/ai-voice-agent-latency-how-fast-your-phone-bot-must-reply)
- An externally measured 2026 comparison of Pipecat, LiveKit and GPT-Live found median latencies of about 2.4–3.1 s. It notes that no standard says how many milliseconds of difference become noticeable in a call. — [arXiv 2611.19118](https://arxiv.org/pdf/2611.19118)

### Inferences
- With push-to-talk, the key release is an unambiguous end of turn. The listener's prediction problem disappears, but the person still expects a sign of uptake within the human window. Something perceptible should happen within about 200 ms of release (aim for under 120–200 ms), and some vocal or clear sound response before about 600–700 ms. After that, silence reads as trouble or reluctance.
- Katniss's current first speech comes at about 0.7 s (whisper) plus the time to play the acknowledgement. If the acknowledgement is pre-rendered audio that is fine. If it goes through the ~1 s TTS, it arrives at about 1.7 s, well past the "trouble" threshold. Rule: the fixed acknowledgements must be pre-synthesised clips (cached WAVs) that start within about 50 ms of the transcript being ready, and an instant non-speech cue should cover the 0.7 s whisper window (see §5).
- Substantive content first arrives at about 0.7 + 1.5 + 1.0 ≈ 3.2 s at best. That sits between the "tolerated" 1.5 s and the "clearly hurts" 4 s of Maslych et al., so cutting the TTS first-audio time (stream by sentence or clause, pre-warm the model) pays off more than any filler.
- Suggested budget after key release:
  - ≤150 ms: visual and earcon confirmation.
  - ≤800 ms: first voice (acknowledgement, or a direct answer for fast-path requests).
  - ≤2.5 s: first content-bearing line.
  - ≤4 s: progress line, if nothing has been said since the acknowledgement.
  - Beyond 6–7 s: one content-bearing update or a partial result, never a bare "still working".

### Gaps
- No peer-reviewed study found that gives a millisecond threshold for an audio-only, push-to-talk desktop assistant. The thresholds above are carried over from human conversation (600–700 ms) and VR or embodied agents (1.5 / 4 / 6.5 s).
- The full Stivers 2009 PMC text was blocked, so per-language figures come from the Levinson & Torreira summary table.

## 2. When do filler acknowledgements help, and when do they annoy?

### Takeaway
Fillers reduce perceived waiting only when the wait is long (about 4 s or more). At about 1.5 s they add nothing. Generic, repeated or tonally mismatched fillers make the agent seem less intelligent and likeable, and "jittery". The best fillers are short, specific to the request ("Let me check Robin's messages") and varied. Skip them when the answer is immediate.

### Cited Findings
- Natural spoken fillers improved perceived response time at 4 s and 6.5 s delays but not at 1.5 s. They did not remove the broader harm of delay. — [Maslych et al., arXiv 2507.22352](https://arxiv.org/html/2507.22352); [ACM DOI](https://dl.acm.org/doi/10.1145/3719160.3736636)
- "Wait for It" (18 participants, VR, LLM latency about 2.0 s with range 1.5–4 s), tested 24 pre-recorded context-agnostic fillers ("Hmm", "Let me see") played about 0.5 s after the user stopped. — [arXiv 2610.23336](https://arxiv.org/html/2610.23336)
  - Fillers ranked between the spinner and gestures; they were the most distracting cue (M = 2.78) and were called "jittery" and tonally mismatched.
  - The authors recommend "Silence + Gesture >> Random Fillers", and omitting fillers if they cannot be emotionally contextual.
- In embodied agents, all fillers improved perceived response time. Only context-specific fillers improved social perception. — ["Don't Just Fill the Silence", ACM TAP](https://doi.org/10.1145/3841187)
- Jeong et al. (2019, 26 participants): heavy use of simple fillers made conversational agents seem less intelligent and less likeable in task-oriented talk, with no gain in human-likeness. Lew et al. (2018): users rank contextually appropriate replies above faster generic ones. — cited in [ConvFill, arXiv 2511.07397](https://arxiv.org/html/2511.07397v1)
- ConvFill (2025) shows the state of the art: a 360M on-device model answers instantly with a context-sensitive sentence while a cloud model streams knowledge chunks in.
  - The example filler is "Let me check the forecast for Tokyo…", a sentence about the request rather than "um".
  - If no chunk has arrived after 1 s, it emits a silence token instead of padding.
  - Time to first token is about 0.17 s, against 0.74–10.9 s for the backend alone.
  - — [arXiv 2511.07397](https://arxiv.org/html/2511.07397v1)
- OpenAI's voice prompting guide on "preambles", the line spoken before reasoning or tool use. — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting), [Realtime prompting cookbook](https://developers.openai.com/cookbook/examples/realtime_prompting_guide)
  - Place it "immediately before substantive reasoning or tool use".
  - "Use one short sentence", never more than two.
  - "Vary the wording across turns".
  - Skip it when "the answer is direct and can be given immediately", and skip it for lightweight tool calls.
  - Describe the action, not the reasoning. "I'll check that order now" is the good example; "Let me think…" and "I am now going to access the tool…" are the bad ones.
  - Models over-use sample phrases and sound robotic unless told to vary them.
- Retell lists backchannel and filler words as opt-in settings (`enable_backchannel` defaults to false; `backchannel_frequency` 0–1, default 0.8). Its community reports agents that "keep saying uh, um" and say too much backchanneling, and adding filler responses to the system prompt did not remove the delay. — [Retell docs](https://docs.retellai.com/build/interaction-configuration), [Retell community: too much backchanneling](https://community.retellai.com/t/too-much-backchanneling/1909), [Retell community: latency](https://community.retellai.com/t/performance-related-configurations-and-noticeable-latency-during-live-calls/747)
- Unverified preprint claim of a 30–40% drop in perceived latency from fillers. — [ResearchGate](https://www.researchgate.net/publication/389392946_Real-time_Latency_Reduction_With_A_Filler-based_Conversational_Approach)

### Inferences
- Rules for Katniss's fixed acknowledgement:
  - (a) Play it only when the predicted time to the first content line is over about 1.5 s. Fast-path answers (timer started, todo added) go straight to the answer with no "Okay".
  - (b) Keep a pool of 6–12 pre-rendered variants, never the same one twice in a row, and none repeated within the last N turns.
  - (c) Prefer variants that reflect the request type ("Looking", "One sec, checking Slack"). The cheap way is to choose the clip by intent from the transcript, using a keyword or fast-path classifier.
  - (d) Do not stack it with the LLM's preamble. If the preamble will arrive within about 1.5 s of the acknowledgement, let the preamble play instead. Two openers back to back ("Okay." … "Let me check.") sounds like a log.
- The LLM's pre-tool line follows OpenAI's guide: one short sentence, names the concrete thing ("Checking Robin's DMs"), varied, skipped for fast tools (those under about 1 s).
- "Still on it" at 4 s fits the evidence on timing (fillers help at 4 s and beyond). It should still come from a varied pool, and from the second occurrence on it should say something about the work ("Still going through the threads").

### Gaps
- No audio-only, desktop-assistant study of filler frequency was found. The repetition threshold (how often the same filler becomes annoying) is not quantified anywhere I found.
- No public, quantified Vapi, Pipecat or LiveKit write-up on filler words was found. Vendor material is configuration docs and forum threads.

## 3. How should progress updates be paced during multi-second work?

### Takeaway
No study directly measures how to pace step lines. The best guidance combines three sources: the preamble rule (one short sentence immediately before slow tool work, skipped for fast work), the evidence that natural cues help only past about 4 s, and ConvFill's "stay silent when you have nothing new" design. Updates should carry information, partial results included, rather than state that work is happening.

### Cited Findings
- Speak a preamble only before tool calls that may take noticeable time. Skip it for lightweight calls. — [OpenAI Realtime prompting cookbook](https://developers.openai.com/cookbook/examples/realtime_prompting_guide)
- "Give one step at a time unless the user asks for the full procedure." "Direct answers: Use 1-2 short sentences." "Ask one question at a time." — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting)
- ConvFill weaves each knowledge chunk into speech as it arrives (partial results first). Without new knowledge it emits silence after 1 s rather than inventing padding. — [arXiv 2511.07397](https://arxiv.org/html/2511.07397v1)
- Fillers help at 4 s and 6.5 s, artificial "processing" indicators do nothing, and delay still hurts competence ratings. — [arXiv 2507.22352](https://arxiv.org/html/2507.22352)
- Within a single speaker's turn, pauses are about 140 ms longer than gaps between speakers. People tolerate pauses inside a turn that has started better than silence before it. — [Levinson & Torreira 2015](https://pmc.ncbi.nlm.nih.gov/articles/PMC4464110)

### Inferences
- Pacing rules:
  - At most one step line per about 3 s (current rule, kept). Never two consecutive lines without new content.
  - A line must name a new object or result, not a verb of processing ("Found three threads from Robin" beats "Searching").
  - Stay silent if the next result is expected within about 1.5 s.
- Give partial results first. As soon as the first tool returns something usable, start the answer with it ("Robin sent three things. First, …") while the rest is still running. A turn that has started buys tolerance for pauses within it. This needs the answer to be able to stream before the last tool call finishes.
- With 1–4 round trips of 1.5 s, a four-step task takes about 6 s or more before the answer. Plan for: acknowledgement (or a direct preamble), a step line with content at about 2.5–3 s, a partial result or second step at about 5–6 s, then the answer. If the plan allows, collapse round trips by running tools in parallel; the evidence says fewer seconds beats better fillers.

### Gaps
- No empirical study found on the best interval between progress utterances in voice agents. The ~3 s rule is a design choice, not something the evidence fixes.

## 4. Barge-in, interruption and repair

### Takeaway
In human talk, overlap is brief: the modal overlap length is about 100 ms, and competitive overlaps get resolved quickly (Schegloff's overlap-resolution device). Most overlaps (73%) are backchannels, not attempts to take the turn. The engineering practice: stop audio at once, trim the model's memory of the reply to what was actually played, don't apologise at length, and (hands-free) don't treat backchannels or echo as interruptions.

### Cited Findings
- Switchboard: overlaps between turns are 30.1% of floor transfers. Overlap duration has a mode of 96 ms, median 205 ms and mean 275 ms. Overlap is under 5% of the speech stream (3.8%). 73% of sampled overlaps involve backchannels. — [Levinson & Torreira 2015](https://pmc.ncbi.nlm.nih.gov/articles/PMC4464110)
- Schegloff (2000, Language in Society 29(1):1–63) describes an "overlap resolution device" by which competitive overlaps get resolved; overlap is part of the ordinary turn-taking system, not a breach of it. — [Cambridge](https://cambridge.org/core/services/aop-cambridge-core/content/view/S0047404500001019), [EMCA wiki](https://mail.emcawiki.net/Schegloff2000). Exact beat-level timing not verified.
- Engineering practice for the model's context. — [DEV: keep memory to what was heard](https://dev.to/aqibnawab/when-the-caller-cuts-in-keeping-a-voice-agents-memory-to-what-was-actually-heard-28lh), [HybridClaw PR](https://github.com/HybridAIOne/hybridclaw/pull/2021), [AgentScope](https://docs.agentscope.io/en/versions/2.0.9/building-blocks/realtime/speech-to-speech), [pi-audio issue](https://github.com/ai-ecoverse/pi-audio/issues/11)
  - Track what was actually played, separately from what was generated, and on barge-in cut the model's history to the played part. OpenAI Realtime does this with `conversation.item.truncate`.
  - Track the playout position as close to the speaker as possible.
  - When unsure, round down: drop a word whose hearing is uncertain.
  - Keep the full transcript for the UI, and apply the cut only to the model's context.
  - Test by interrupting mid-sentence and asking "what did you just say?"
  - Do not stop on any sound. Plain voice-activity detection causes false cuts and echo; use an energy threshold and a grace period after playback starts.
- Hume says its end-of-turn detection uses tone of voice, and calls end-of-turn detection the bottleneck to answering fast without interrupting. — [Hume EVI docs](https://dev.hume.ai/docs/speech-to-speech-evi)
- The Echo pauses its own speech when it hears its wake word, which mimics people pausing briefly to cue their partner. — [NN/g](https://www.nngroup.com/articles/audio-signifiers-voice-interaction/)

### Inferences
- Push-to-talk barge-in (key pressed again):
  - Fade TTS out over about 50–100 ms within about 100 ms of the key press. That is about the modal human overlap length, so it feels like yielding rather than a cut.
  - Flush the speech queue and the step lines. Cancel or pause the pending LLM turn according to its class: reads are cancelled, writes already sent are noted.
  - Record the played prefix (to the word, rounding down) as her turn in the conversation context, with an "[interrupted]" marker.
  - Say nothing on interruption. The person is about to speak and the listening cue is the acknowledgement. Humans who are overlapped simply drop out.
  - On the next turn the model can do repair if it is relevant ("Sorry, go ahead" is not needed). If the new utterance is "no, the other one", the played prefix is in context to resolve it.
- Resuming: if the new utterance is empty or a short "go on" or "continue", resume from the start of the interrupted sentence, not mid-word. Resuming mid-sentence sounds mechanical; humans restart the unit of talk. This is an inference, not a sourced result.
- Hands-free later:
  - Require about 300–500 ms of user speech (or a few words of transcript) before barging in.
  - Ignore backchannel tokens ("mhm", "yeah", "okay") while she is speaking.
  - Use echo cancellation and a grace period after playback starts.
  - Consider "duck, then decide": drop TTS volume at once on detected speech and stop fully only if it proves to be a real turn.

### Gaps
- No controlled user study found on whether the assistant should acknowledge being interrupted aloud. Exact Schegloff timings (beats) not verified from the primary text.

## 5. Backchannels and listening cues (push-to-talk now, hands-free later)

### Takeaway
Under push-to-talk the person owns the floor, so spoken backchannels ("mhm") during their speech are unnecessary and risk being transcribed as their own speech. The listening cue should be visual (Island state, a live level meter or partial transcript) plus a small, consistent set of earcons. For hands-free, use a semantic or audio turn-end model on top of VAD, with a short floor for the silence wait and a ceiling of about 2.5–3 s.

### Cited Findings
- Earcons should be few, distinct and consistent; if you have to teach users what an earcon means, don't use it; their job is to be heard but not distract. — [Google conversation design: earcons](https://developers.google.com/assistant/conversation-design/earcons)
- Listening cues are a standard pattern: Siri plays a two-tone beep after its activation phrase to signal it is listening. — [NN/g: audio signifiers](https://www.nngroup.com/articles/audio-signifiers-voice-interaction/)
- Backchannels are a configurable feature in telephony agents (Retell `enable_backchannel`, default off; default words "okay", "uh-huh", "mhmm", "yah"). Users complain about too much backchanneling. — [Retell docs](https://docs.retellai.com/build/interaction-configuration), [Retell community](https://community.retellai.com/t/too-much-backchanneling/1909)
- LiveKit turn handling. — [LiveKit turn detector docs](https://docs.livekit.io/agents/logic-structure/turns/turn-detector/), [PyPI](https://pypi.org/project/livekit-plugins-turn-detector)
  - Default endpointing `min_delay` is 0.5 s and `max_delay` 3.0 s. With the multimodal (audio) turn detector they are 0.3 s and 2.5 s, because the model predicts completion.
  - If the model gives no prediction within about 1 s, the turn is committed anyway.
  - The deprecated text detector takes about 50–160 ms per turn (396 MB). Its true-positive rate is about 99.3%, and its true-negative rate runs from 85–96% depending on the language.
  - Eagerness is tuned with `unlikely_threshold`.
- Pipecat Smart Turn v3 is audio-native, based on Whisper Tiny plus a classifier. — [Daily blog v3](https://www.daily.co/blog/announcing-smart-turn-v3-with-cpu-inference-in-just-12ms/), [v3.1](https://www.daily.co/blog/improved-accuracy-in-smart-turn-v3-1/), [GitHub](https://github.com/pipecat-ai/smart-turn)
  - It is an 8 MB int8 ONNX model under BSD-2.
  - CPU inference takes about 12 ms (up to 57 ms on small cloud CPUs), and about 65 ms end to end in Pipecat.
  - Third-party model cards report about 93% accuracy on 1,000 clips from the v3.2 test set (not from Pipecat). — [HF ONNX card](https://huggingface.co/soniqo/Smart-Turn-v3.2-ONNX)
- One talk reports Smart Turn v3 at 58.9% recall and 68.4% precision on a specific eval, against 87.7% recall and 57.2% precision for a hierarchical end-of-turn model. These are eval-specific numbers. — [AI Engineer World's Fair 2026](https://www.ai.engineer/talks/hMlLw1LeIK8-designing-voice-agents-real-conversations)
- Hume EVI uses tone of voice for end-of-turn detection. — [Hume EVI docs](https://dev.hume.ai/docs/speech-to-speech-evi)

### Inferences
- Push-to-talk cues:
  - On key down: a soft rising earcon (under 150 ms) and the Island entering a "listening" state with a live input-level meter.
  - On key up: a distinct short falling earcon or tick, and the Island switching to "thinking". This covers the 0.7 s whisper window with an uptake signal inside the 200 ms human norm.
  - Optionally show partial transcription while the key is held (only if whisper can stream). Seeing herself understood is the visual form of a backchannel.
  - No spoken backchannels while the key is held.
- Hands-free later: VAD plus a local Smart Turn v3 type model (12 ms on CPU suits this laptop), committing at about 300 ms of silence when the model is confident and falling back to about 2.5 s. Keep the earcons the same as push-to-talk so the cues stay consistent. Whether adding Smart Turn is a new dependency needs the human's approval, per project rules.

### Gaps
- No source found with numeric guidance on earcon length or timing for push-to-talk. The 150 ms figure is inferred from the perceptual thresholds in §1.
- No independent head-to-head benchmark of LiveKit's multimodal detector against Smart Turn v3 was found (LiveKit points to an "eot-bench" leaderboard, not fetched).

## 6. What full-duplex systems show that a half-duplex system can borrow

### Takeaway
Full-duplex models reach human-like gaps of about 160–300 ms by listening and speaking at the same time. Sesame shows that single sentences now match human naturalness, but conversational prosody in context still does not. What carries over to Katniss: start speaking from the first clause, condition prosody on the conversation, and use the user's tone for turn decisions later.

### Cited Findings
- Moshi (Kyutai, 2024) is the first real-time full-duplex spoken LLM. Its theoretical latency is 160 ms and about 200 ms in practice, against about 230 ms for human gaps. It models user and system audio as parallel streams, so overlap and interruption need no explicit turn rules. Its "Inner Monologue" predicts time-aligned text tokens before its audio tokens. — [arXiv 2410.00037](https://arxiv.org/html/2410.00037v1), [Kyutai PDF](https://kyutai.org/Moshi.pdf)
- Sesame CSM, from Sesame's "Crossing the uncanny valley" post. — [Sesame research](https://www.sesame.com/research/crossing_the_uncanny_valley_of_voice), [R&D World](https://www.rdworldonline.com/the-rd-story-behind-sesame-ai-the-startup-that-just-open-sourced-its-groundbreaking-voice-generation-model/)
  - "Voice presence" needs emotional intelligence, conversational dynamics ("timing, pauses, interruptions and emphasis"), contextual awareness and a consistent personality.
  - Without context, raters showed no preference between CSM and human recordings. With 90 s of prior context, they consistently preferred the humans, so the gap left is prosody in context.
  - CSM "can only model the text and speech content… not the structure of the conversation itself". Sesame expects fully duplex models to learn those dynamics.
  - The co-founder says the model is "still too eager and often inappropriate in its tone, prosody and pacing".
  - CSM was trained on sequences of about 2 minutes of speech and has been open-sourced.
- Hume EVI 3: under 300 ms on top hardware (in practice it depends on network and implementation). A vendor-run blind test (1–3 minute conversations) rated it above GPT-4o on seven dimensions, including interruption handling, naturalness and response speed. It feeds the user's pitch, rhythm and timbre into the model and uses tone for end-of-turn detection. — [Hume EVI 3 blog](https://www.hume.ai/blog/introducing-evi-3), [Hume docs](https://dev.hume.ai/docs/speech-to-speech-evi). The search summary reported a Hume docs note that EVI and TTS APIs are being sunset (access ending 2026-11-13). Not independently verified.
- OpenAI Realtime guidance: "Deliver your audio response fast, but do not sound rushed", 2–3 sentences per turn, one question at a time. — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting)

### Inferences
- Borrow these:
  - (1) Stream TTS by clause. Moshi's text-ahead-of-audio idea in a half-duplex system means starting synthesis on the first clause of each LLM line rather than the whole reply. This attacks the ~1 s first-audio cost directly.
  - (2) Pass the previous one or two utterances (hers and the person's) to the TTS as context, if Qwen3-TTS supports a context or style prompt, so prosody follows the conversation. Sesame's result says this is where naturalness now fails.
  - (3) Keep spoken turns to 1–3 short sentences.
  - (4) For hands-free later, use prosody (tone) to detect the end of a turn, not silence alone.
- What does not carry over: real overlap and backchannelling while the person speaks. With push-to-talk and a separate TTS, deliberate overlap would sound like a bug.

### Gaps
- No independent (non-vendor) measurements of Hume EVI 3 or Sesame turn timing were found. Moshi's numbers are self-reported.

## 7. How the end of a task should sound, and handling follow-ups in the same conversation

### Takeaway
Evidence here is thin. Voice guidance favours 1–2 short sentences, one point at a time and results stated as outcomes. Contextually appropriate replies beat fast generic ones. Follow-ups like "and Robin too" depend on keeping the full conversation context, including what was actually played, and the conversation-analysis result that pauses within a turn are tolerated better than silence before it.

### Cited Findings
- "Direct answers: Use 1-2 short sentences." "Give one step at a time unless the user asks for the full procedure." Read numbers digit by digit, phone numbers in 3-3-4 groups, money in words. — [OpenAI voice prompting](https://developers.openai.com/api/docs/guides/voice-prompting)
- Users rank contextually appropriate responses above faster generic ones (Lew et al. 2018, cited). — [ConvFill, arXiv 2511.07397](https://arxiv.org/html/2511.07397v1)
- Sesame: contextual awareness and consistent personality are part of "voice presence". Prosody in context is the remaining gap from humans. — [Sesame research](https://www.sesame.com/research/crossing_the_uncanny_valley_of_voice)
- The model's context must hold what the person actually heard (trim on barge-in), so that follow-ups like "the second one" refer to what was spoken. — [DEV: keep memory to what was heard](https://dev.to/aqibnawab/when-the-caller-cuts-in-keeping-a-voice-agents-memory-to-what-was-actually-heard-28lh)

### Inferences
- Ending a task:
  - State the outcome in one sentence in the person's terms ("Done. Robin has the summary."), not a list of steps ("I searched… I found… I posted…").
  - Mention side effects only if they matter.
  - End with falling, final intonation and no closing question, unless a decision is really pending. A habitual "Anything else?" is a call-centre pattern.
  - For previews that need confirming, end with the single question ("Send it?").
- Follow-ups:
  - Keep the conversation open for an idle window (the existing `idle_secs`). Treat a follow-up turn that has no explicit verb ("and Robin too", "the second one", "no, tomorrow") as an edit of the last action, resolved against the last action's arguments and the played text.
  - Answer follow-ups with even less ceremony: skip the acknowledgement clip when the fast path or the last plan applies directly.
  - Shorten the gap expectation as well. A follow-up is the second pair part of an ongoing exchange, so aim for the shortest path (≤800 ms to voice).
- A single line in the closing turn should not repeat the progress lines already spoken. Each thing is said once.

### Gaps
- No empirical study found on how a voice assistant's closings or its handling of elliptical follow-ups ("and X too") affect how human it feels. The rules above are inferences from conversation-analysis norms and vendor prompting guidance, and should be tested with this user.

## Summary: suggested changes to the Katniss flow (inferences, for the report writer)
1. Add an instant (≤150 ms) earcon plus Island state change on key down and on key up. This covers whisper's 0.7 s and meets the ~200 ms human uptake norm.
2. Pre-render the acknowledgements, vary them (6–12 variants, no repeats in a row), choose them by intent, and skip them on the fast path and when the LLM preamble will follow within about 1.5 s. Never play acknowledgement and preamble back to back.
3. Cut time to first audio: stream TTS by clause and pre-warm it. Run independent tools in parallel to collapse round trips. Fewer seconds beats better fillers (the delay effect was ηp² .42; the filler effect .08).
4. Step lines must carry content (the object or the result) and give partial results as soon as they exist. "Still on it" at 4 s from a varied pool, and from the second time on it names what she is doing. Keep the ≥3 s spacing and stay silent if a result is expected within about 1.5 s.
5. Barge-in: fade out within about 100 ms, no spoken apology, trim the context to the played words (rounding down) with an interrupted marker, and resume from the start of the sentence on "go on".
6. End of task: a one-sentence outcome, no habitual closing question. Follow-ups within `idle_secs` are edits of the last action, resolved against what was played.
7. Hands-free later: VAD plus a local audio turn model (Smart Turn v3 class, about 12 ms on CPU, 8 MB), commit at about 0.3 s when confident and at about 2.5 s at most, barge-in only after about 300–500 ms of real speech, and ignore backchannel words.
