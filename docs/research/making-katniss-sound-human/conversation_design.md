# Conversation design: making Katniss's spoken replies sound like a person, not a formula

Scope: acknowledgements, progress updates while working, answers, clarifying questions, confirmations of actions, refusals/limits, errors, closings, and how to vary them while keeping one personality (direct, few words, calm, warm without fuss, honest when unsure, protective of the person's time). English, push-to-talk, laptop work assistant.

Source note: the Google Conversation Design and Amazon Alexa pages are from the Assistant/Alexa-skills era (roughly 2018 to 2021) and are still online. I could not read the full text of several primary sources (Fischer et al. CUI 2019 and the Giangola Medium article both returned 403; the Alexa "What Alexa says" page returned 404). Where I give classic conversation-analysis (CA) claims that I could not verify this session, they are in the Gaps sections, labelled.

---

## 1. What do the established conversation design guides say about variation, acknowledgements, discourse markers, confirmation, progressive disclosure, error/repair and persona?

### Takeaway
The guides agree on a few things. Confirm implicitly most of the time by working the understood detail into the reply. Confirm explicitly only when an action is costly or can't be undone, such as sending, deleting or paying. Acknowledgements are useful, but starting every reply with the same one ("Okay") is the classic thing that makes a voice sound robotic, so vary them and sometimes leave them out. Keep replies as short as possible, because people hear them again and again. The personality stays fixed while the wording varies.

### Cited Findings

**Acknowledgements (Google)**
- Google defines acknowledgements as short words or phrases that show input was received. They reassure users they were heard and make the dialog feel fluid. Unlike discourse markers, they can stand alone. — [Google, Acknowledgements](https://developers.google.com/assistant/conversation-design/acknowledgements)
- Google's listed words are "Okay", "Sure", "Alright", "Thanks", "Got it". After a completed task it suggests varying among "Done", "Got it", "Alright", "There", "You got it", "Sure". — [Google, Acknowledgements](https://developers.google.com/assistant/conversation-design/acknowledgements)
- Pitfalls Google names: starting every response with "Okay" makes the persona sound robotic, so add randomization. Skip some acknowledgements within dialogs to avoid monotony. Avoid "Sure" or "Got it" after the user declines an offer, because those words signal agreement; use "Okay, then", "Okay" or "No problem" instead. With no acknowledgement at all, users may not know whether their input was saved and the dialog can feel abrupt. — [Google, Acknowledgements](https://developers.google.com/assistant/conversation-design/acknowledgements)

**Discourse markers (Google)**
- Discourse markers signal how an utterance relates to what came before or what comes next, which makes dialog sound "natural and fluid" rather than "robotic and stilted". They can't stand alone, and removing one doesn't change the truth of the sentence. — [Google, Discourse markers](https://developers.google.com/assistant/conversation-design/discourse-markers)
- Specific uses: "and"/"also" add to the previous utterance; "now" changes topic; "so" marks cause and effect and also works as a turn-taking transition; "by the way" introduces something tangential but highly relevant; "otherwise" only when the contrary case is informative. Number list items and give an overview first. Leaving out "so" makes the conversation sound robotic and makes users work harder to connect ideas. — [Google, Discourse markers](https://developers.google.com/assistant/conversation-design/discourse-markers)
- Google treats acknowledgements, discourse markers and implicit confirmations as three different devices. They are often confused, though they can be combined in one prompt. — [Google, Discourse markers](https://developers.google.com/assistant/conversation-design/discourse-markers)

**Confirmations (Google)**
- Confirmations show users how their input was understood so they can correct mistakes at once. They also build common ground. They apply to parameters (details said or implied) and to actions (about to happen, or done). — [Google, Confirmations](https://developers.google.com/assistant/conversation-design/confirmations?hl=en)
- From most to least common:
  - implicit confirmation of parameters (common: "users require this context to understand the response")
  - implicit confirmation of actions (common: acknowledge completed actions unless self-evident, and say what was done and where it went)
  - no confirmation of actions (uncommon: e.g. "stop", "cancel")
  - no confirmation of parameters (rare: simple high-confidence input such as yes/no; don't say "Ok, yes")
  - explicit confirmation of actions (rare: hard-to-undo actions such as deleting data or completing a transaction)
  - explicit confirmation of parameters (rare: names, addresses, messages sent on the user's behalf; confirm the exact message before sending)

  — [Google, Confirmations](https://developers.google.com/assistant/conversation-design/confirmations?hl=en)
- "Don't belabor confirmations by focusing on what your Action heard or what the user said." Support one-step corrections ("No, 7 AM") without restarting. — [Google, Confirmations](https://developers.google.com/assistant/conversation-design/confirmations?hl=en)
- James Giangola (Google) describes implicit confirmation as repeating a key piece of the request so users know whether they were understood. It makes a design "forgiving" when recognition fails. Explicit confirmation hands the turn back to the user and makes the dialog feel slow when used often. (Search-snippet summary; the full article returned 403.) — [Giangola, "You Can Say That Again", Google Design](https://medium.com/google-design/you-can-say-that-again-the-role-of-repetition-in-conversation-design-55937ef0f0ba)

**Variety and randomization (Amazon)**
- Alexa guidance: add variety where users hear the same prompt often (opening and closing prompts, confirmations, task-completion congratulations), and use variety to show personality. — [Alexa Voice Design Guide (search excerpt)](https://developer.amazon.com/fr/designing-for-voice/what-alexa-says/); [Five benchmarks for writing dialog](https://developer.amazon.com/en-US/blogs/alexa/alexa-skills-kit/2019/08/five-benchmarks-for-writing-dialog-that-sounds-great-to-alexa-customers)
- "Things every Alexa skill should do: include a variety of responses". It names three anti-patterns: the same welcome each session, the same reprompt after every turn, and the same phrasing for repeated information. Alternatives offered to "OK" are "Got it", "Great", "Sounds good". The method is a phrase list plus a random pick. It cites no data, only an analogy: a colleague who gives the same greeting every morning stops getting engagement. — [Amazon Alexa blog](https://developer.amazon.com/blogs/alexa/post/d69af9a4-14c8-4214-b265-78130da8fd59/things-every-alexa-skill-should-do-include-a-variety-of-responses)
- Amazon's skill recipe randomizes welcome greetings, confirmation messages, speechcons and sounds with a `randomPhrase()` helper. — [Alexa skill recipe: randomize your responses](https://developer.amazon.com/blogs/alexa/post/37e732b7-48fa-4940-9f12-9ffde7eeeaf8/alexa-skill-recipe-randomize-your-responses-to-add-variety-to-your-skill)

**Alexa Conversations dialog design (Amazon)**
- Acknowledge briefly what was captured, then move on: "Got it. What type of icing would you like?" When the user gives several details at once, summarize them: "Chocolate full sheet cake, got it. What type of icing…?" — [Alexa, Dialog design for Alexa Conversations](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)
- Use explicit confirmation only for high-risk actions ("Okay, that's one order of the cheesecake special, right?"), and use confirmations sparingly: "ask whether a user would want to wait to hear the action confirmed." — [same](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)
- When re-prompting for a missing detail, reuse the structure of the original prompt in a shorter form: "And what size?" Don't hand-hold. — [same](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)
- Keep a consistent personality; responses that break from it feel jarring. — [same](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)
- Errors: say what failed and offer an alternative ("Unfortunately, it looks like our ordering system is down. Would you like me to call the restaurant for you?"). On no response, restate the options. — [same](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)
- Turn-taking: when the user over-answers, take everything and ask for the next missing piece. Allow one-step self-correction ("Actually, make that a full size"). Offer related features only after the goal is done, never mid-task. — [same](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)

**Apple (Siri HIG, Writing HIG)**
- "Keep responses as succinct as possible. People might interact with Siri frequently, so they may hear the same response multiple times when answering follow-up questions or dealing with errors." — [Apple HIG, Siri](https://developer.apple.com/design/human-interface-guidelines/siri.md)
- Clarifying questions should be phrased about the task, e.g. "Who should I send it to?" — [Apple HIG, Siri](https://developer.apple.com/design/human-interface-guidelines/siri.md)
- "Check each word to be sure it needs to be there. If you can use fewer words, do so. When in doubt, read your writing out loud." — [Apple HIG, Writing](https://developer.apple.com/design/human-interface-guidelines/writing.md)
- Apple UX writing team: split dense copy into single sentences, trim each, and read it aloud to make it conversational. — [Q&A with the Apple UX writing team](https://developer.apple.com/news?id=5mcfho5g)

**NN/g**
- NN/g's tone framework has four dimensions: humor, formality, respectfulness, enthusiasm. Its summary reports that casual, conversational tones scored best for perceived friendliness and trustworthiness. — [NN/g tone-of-voice topic](https://www.nngroup.com/topic/tone-voice/)
- In NN/g's usability study of Alexa, Google Assistant and Siri, the assistants worked well only for limited, simple queries with short answers. — [NN/g voice topic](https://www.nngroup.com/topic/voice/)

### Inferences
- Katniss's current fixed ack ("On it.") breaks the most-cited rule in these guides: the same acknowledgement opens every turn. The guides prescribe three fixes, and they work together: (a) vary the wording, (b) drop the acknowledgement entirely on some turns, (c) replace a generic acknowledgement with an implicit confirmation of the parameter ("Jazer's thread…", "Tuesday's todos…"). That last one makes the acknowledgement informative and naturally different every time.
- Her confirmation pattern ("I'll send Jazer yesterday's Daybook. Send it?") is the right category (explicit confirmation of an outside action with a message on the user's behalf). The guides add two refinements: read back the parameter that is most likely to be wrong (the recipient, the date), and accept a one-step correction ("No, to Pia").
- Google's "Okay, then" or "No problem" after a refusal, rather than "Got it" or "Sure", maps directly onto her "No" branch of a confirm: "Okay, not sending it." / "Left it as a draft."

### Gaps
- I couldn't fetch Google's Persona, Errors or Apologies pages, or Microsoft's Bot Framework and Voiceflow/Rasa guidance, within the call budget. The claims above are limited to the Google, Amazon, Apple and NN/g pages actually read.
- I didn't read the Alexa "What Alexa says" page directly (404). The one-breath test and the adaptive-prompts guidance are known from it but were not verified this session.

---

## 2. What do conversation analysis and linguistics say about how people acknowledge, signal work, update, repair and confirm, and how does phrasing depend on context?

### Takeaway
People manage two things at once: grounding (showing they understood, with as little joint effort as possible) and progressivity (keeping the activity moving). Acknowledgement tokens are not interchangeable. "Mm", "yeah", "right" and "okay" each do a different job, and timing itself carries meaning: gaps between turns are very short across languages, while long gaps and in-breaths mark something effortful or unwelcome. A human's wording follows the situation, not a lexicon. That is why one fixed acknowledgement sounds wrong.

### Cited Findings
- **Grounding (Clark & Brennan 1991, classic):** each contribution has a presentation phase and an acceptance phase, in which the addressee gives evidence of understanding. — [Clark & Brennan 1991 (PDF)](https://web.stanford.edu/%7Eclark/1990s/Clark,%20H.H.%20_%20Brennan,%20S.E.%20_Grounding%20in%20communication_%201991.pdf); [Wikipedia summary](https://www.wikipedia.org/wiki/Grounding_in_communication)
- **Kinds of evidence of understanding:** acknowledgement or backchannel, repetition, demonstration (paraphrase, reformulation, completion), and a relevant next contribution. Demonstration is usually stronger evidence than a bare acknowledgement, and the exact ranking is debated. — [Fernández, NASSLLI 2016 grounding slides](https://staff.fnwi.uva.nl/r.fernandezrovira/teaching/nasslli2016/day3-nasslli2016.pdf); [Traum, grounding lecture](https://people.ict.usc.edu/~traum/ESSLLI2015/barcelona-grounding8-13-15-lecture4.pdf)
- **Least collaborative effort (Clark & Wilkes-Gibbs 1986, classic):** participants minimize the total effort both sides spend on a contribution. A speaker may spend more words if that saves the listener more confusion. — [Wikipedia, Grounding in communication](https://www.wikipedia.org/wiki/Grounding_in_communication)
- **Progressivity (CUI 2019):** Fischer, Reeves, Porcheron and Sikveland use CA to examine the orientation toward progressivity in talk ("keeping things moving") in recordings of voice interactions in homes. They argue it can guide response design and propose five questions for designers. — [Fischer et al. 2019, CUI (record)](https://cronfa.swan.ac.uk/Record/cronfa55709); [EMCA wiki entry](https://emcawiki.net/Fischer2019)
- **Response tokens differ (Gardner 2001; 1997; 2007):** "mm" is a weak, variable acknowledging token, weaker than "yeah". "Right" can mark that a new piece of information connects to what came before (epistemic progression), can confirm ("that's right"), and can mark a change of activity like "alright/okay". — [Gardner, *When Listeners Talk* (Benjamins)](https://benjamins.com/catalog/pbns.92); [Gardner 2007, "The Right connections", Language in Society](https://resolve.cambridge.org/core/journals/language-in-society/article/abs/right-connections-acknowledging-epistemic-progression-in-talk/4C0B55D3139CA287CB2AC66C531A0355)
- **Turn timing is near-universal (Stivers et al. 2009, PNAS):** across 10 languages people avoid overlap and minimize silence between turns. Average gaps vary by language within about 250 ms of the cross-language mean, and the same factors explain faster versus slower responses in every language. — [Stivers et al. 2009, PubMed](https://pubmed.ncbi.nlm.nih.gov/19553212/); [PMC full text](https://pmc.ncbi.nlm.nih.gov/articles/PMC2705608)
- **Effortful answers start later, with an in-breath (Torreira, Bögels & Levinson 2015):** answers preceded by an in-breath had a modal latency of 576 ms versus 100 ms without one. Short answers are said on residual breath; longer ones more often follow an in-breath. — [Frontiers in Psychology 2015](https://www.frontiersin.org/journals/psychology/articles/10.3389/fpsyg.2015.00284/full)
- **Preference and timing (Kendrick & Torreira 2015):** a study that set out to reproduce and specify the classic finding that dispreferred responses (no, refusals, disagreement) tend to be delayed, and to test whether timing alone signals the kind of response. — [Kendrick & Torreira 2015 (White Rose eprint)](https://eprints.whiterose.ac.uk/116177/1/Kendrick_and_Torreira_2015_.pdf)

### Inferences (design consequences)
- **Choose the token by its function, not at random.**
  - Taking on a request: "Sure.", "Yep.", "Mm-hm." (or nothing)
  - Taking on information that connects to what she knows: "Right."
  - Moving to the next phase: "Okay, so…", "Alright."
  - Receiving news: "Ah." (background knowledge: Heritage's "oh" as change-of-state token, see Gaps)

  Random selection from one flat list of synonyms ("On it" / "Got it" / "Sure") lowers the repetition but still sounds slightly off, because those tokens aren't interchangeable.
- **Demonstrate rather than acknowledge.** The strongest and cheapest evidence of understanding is a relevant next contribution that contains the understood detail. "Three todos for today." is better grounding than "Checking your todos." followed by the list. When the answer comes quickly, the answer is the acknowledgement.
- **Timing carries meaning.** Human gaps are short, and long or in-breath-preceded gaps signal an effortful or dispreferred answer. So:
  - (a) If the answer is ready almost at once, skip the acknowledgement.
  - (b) If it will take seconds, give a short holding move early, before the silence starts to sound like trouble.
  - (c) Bad news, refusals and "I couldn't find it" sound more natural with a brief preface ("Hm.", "Not quite.", "So…") than when blurted, and never with a cheerful token first.
- **Context-dependence: how a human executive assistant's wording shifts.** These are inferences from the principles above, not measured findings.
  - *Difficulty or expected duration:* trivial gets no acknowledgement or a demonstrated answer; a few seconds gets a one-word or topical holding line; long work gets a commitment plus a rough time frame ("That'll take a minute. I'll tell you when it's done.").
  - *Urgency:* urgent requests get fewer tokens and no preface.
  - *First versus fifth request in a row:* the first of a session can carry a little warmth. In a rapid run, acknowledgements shrink to zero or to "Mm." / "Next.", and transitions use "and"/"also" or "and then".
  - *Time of day:* only for greetings and closings ("Morning."), never in every turn.
  - *The person's register and wording:* mirror their terms ("standup notes" if they said standup notes, not "Daybook entries"), their length (a two-word command gets a two-word reply), and their formality. See lexical entrainment in Gaps.
  - *Repeat requests:* the second time a person asks for the same thing, they often want something different (a recheck, an update, a shorter version). A human says "Still the same three." or "Nothing new since ten."

### Gaps
Classic CA claims I know but did not verify this session; all pre-2018. Treat them as background, and verify before citing:
- Schegloff, Jefferson & Sacks (1977): a preference for self-repair; most trouble is fixed by the speaker in the same turn.
- Schegloff (1982): "uh huh" and "mm hm" as continuers that pass on the chance to take a full turn.
- Heritage (1984): "oh" as a change-of-state token marking new information.
- Beach (1993): "okay" as a transition and closing-relevant token.
- Drew (1997): open-class repair initiators ("sorry?", "what?") versus targeted ones ("send it to who?"). Targeted repair initiators locate the trouble, so they cost less joint effort.
- Pomerantz (1984): preferred versus dispreferred response formats; dispreferred ones are delayed, prefaced ("well…"), mitigated and accounted for.
- Raymond (2003): type-conforming "yes/no" first in answers to yes/no questions.
- Brennan & Clark (1996): conceptual pacts / lexical entrainment; partners converge on shared terms, and switching terms implies a different referent.
- Kendrick & Drew (2016): recruitment of assistance.
- The exact average turn gap (often quoted as about 200 ms) and Kendrick & Torreira's specific threshold for dispreferred responses (often quoted as about 700 ms) were not confirmed from text this session.
- I couldn't read Fischer et al.'s five design questions (PDF blocked).

---

## 3. What is known about repetition fatigue in voice UIs, how much variation is enough or too much, and is there evidence on perceived naturalness or human-likeness?

### Takeaway
Advice that repetition bothers people is widespread in practitioner guidance, but there are few hard data on repetition fatigue as such. The empirical studies I found point the other way on length: short, utilitarian replies are rated about as likeable and useful as full sentences and as more efficient. Adding social "naturalness" lengthens dialogs and works against efficiency. Natural-sounding verbal fillers help with perceived waiting time at multi-second latencies, but don't improve overall impressions, and one study cited in that literature found fillers made agents seem less intelligent. For Katniss: vary the wording, keep it short, and let the situation drive the variation rather than adding flourish.

### Cited Findings
- **Keep it short (Haas, Rietzler, Jones & Rukzio, CHI 2022), 72 participants, eight requests, three response styles (minimal, keyword, full sentence):**
  - Alexa, Google Assistant and Siri "almost exclusively respond in full sentences" and refer to themselves as "I".
  - Short responses were perceived as similarly useful and likable and as more efficient, especially for commands, and sometimes easier to understand.
  - There was no definite overall preference, but keyword responses were most preferred in all but three requests. Full sentences were preferred for news and slightly for setting a timer; the very brief confirmation was most preferred for smart-home commands.
  - Younger participants preferred shorter styles.
  - Keyword responses took 67% of the speaking time of full sentences, and minimal confirmations 40%.
  - The authors argue VAs "should be customizable and adapt to users instead of always responding in full sentences."

  — [Haas et al. 2022, CHI (PDF)](https://www.uni-ulm.de/fileadmin/website_uni_ulm/iui.inst.100/1-hci/hci-paper/2022/CHI2022_Keep_it_short.pdf)
- **Naturalness has many meanings (Kim, Yoon et al., CHI 2021):** VUI designers characterize "naturalness" in twelve distinct ways. Adding social-conversation traits to raise naturalness can lengthen dialogs, which conflicts with efficiency. — [UBC news on the CHI 2021 paper](https://cs.ubc.ca/news/2021/04/siri-you-designing-more-natural-voice-agents)
- **Fillers and latency (arXiv 2025, 54 participants, VR LLM agents; latencies 1.5 s, 4.0 s, 6.5 s):**
  - "Natural" fillers (a random pick of six prewritten lines such as "Hmm, let's see…" with a thinking gesture) significantly improved ratings of response time at 4.0 s and 6.5 s.
  - They did not significantly improve engagement, impression, competence or willingness to interact again.
  - A loading icon with a looping sound had no significant effect.
  - Higher latency lowered every measure.
  - Recommendations: keep latency under about 4 s; avoid exaggerated fillers for fast responses, since they can seem rushed; let users personalize fillers.
  - The study didn't measure repetition over time (only six lines).

  — [Mitigating Response Delays…, arXiv 2507.22352](https://arxiv.org/html/2507.22352v1)
- **Related VR study, 24 participants:** any filler made the agent's response time more acceptable than no filler, but had no significant effect on likeability. It cites prior work in which voice agents with conversational fillers were perceived as less intelligent. — [Behavioral and Symbolic Fillers…, arXiv 2508.11781](https://arxiv.org/html/2508.11781v1)
- **Crowd-powered conversational system, N=930:** for shorter delays, fillers increased immersion and shortened the perceived time. — [Making Time Fly, HCOMP](https://ojs.aaai.org/index.php/HCOMP/article/view/18935)
- **Humor as repair (CUI 2023):** humorous responses did repair breakdowns, but participants overall preferred non-humorous responses. — [Humor CUI 2023 postprint](https://vbn.aau.dk/ws/files/756816271/Humor_CUI2023_postprint.pdf)
- A CUI 2024 paper reports that users generally prefer a friendly, engaging tone over a robotic or monotone one. — [PIAS, CUI 2024](https://homes.luddy.indiana.edu/kapadia/papers/pias-cui24.pdf)
- Practitioner claim (no data): "our ears don't like repetition", so use different phrases for the same action, especially confirmations. — [uxdesign.cc, The impact of tone in VUIs](https://uxdesign.cc/the-impact-of-tone-in-voice-user-interfaces-9df48f3a6522)
- Apple's reason for brevity is itself a repetition argument: people hear the same response many times in follow-ups and errors. — [Apple HIG, Siri](https://developer.apple.com/design/human-interface-guidelines/siri.md)

### Inferences
- **Vary, but within one register.** The evidence supports varying the wording of high-frequency moves (acknowledgements, "done", confirmations, "not found") and not adding decoration. Variety should come mainly from content (naming the thing, the count, the person, the time) and from structure (no acknowledgement / one token / one topical clause), and only secondarily from synonyms.
- **"Enough" variety (practical rule, inferred):**
  - Never the same opener two turns in a row.
  - Never the same exact line twice within the last 5 or so uses of that slot.
  - About a third to a half of turns with no acknowledgement token at all.
  - The persona's constants stay fixed: length, calm prosody, no exclamation marks, no "Great!", the same name for things, the same way of asking yes/no.
- **"Too much" variety:** synonyms that change the meaning ("Sure!" vs "Right." vs "Absolutely!"), register jumps (slang one turn, formal the next), jokes, and changing the names of the same things. Each makes her sound like several people, and Amazon names inconsistent personality as jarring.
- **Fillers only when there is real latency (seconds).** Use few of them and keep them understated. Thinking noises shouldn't come before every answer, because they risk "less intelligent" and "rushed".

### Gaps
- I found no longitudinal study measuring repetition fatigue or habituation to a fixed acknowledgement in voice assistants over days or weeks, nor a study that sets the optimal size of a variant pool. The "enough variety" numbers above are design judgment.
- I found no study that directly tests audio-only "let me check" style acknowledgements in a non-embodied voice assistant. The filler studies are in VR or with avatars, so transfer is uncertain.

---

## 4. When should an assistant say nothing as an acknowledgement, and when is a short acknowledgement better? How do good human assistants phrase quick confirmations?

### Takeaway
Say nothing extra when the answer, or the visible result, arrives fast: the answer is the acknowledgement. Give a short acknowledgement when there will be a noticeable wait, when an input was stored and the result isn't otherwise visible, or when the person needs to know the request was taken. Make that acknowledgement topical (name the thing), not generic. Confirm completed actions briefly and say where the result went. Ask before costly or irreversible actions.

### Cited Findings
- Implicit confirmation of completed actions is "common": acknowledge them unless the result is self-evident, and say what was done and where it went. No confirmation is appropriate when the response already shows understanding (e.g. "stop", "cancel"). — [Google, Confirmations](https://developers.google.com/assistant/conversation-design/confirmations?hl=en)
- Missing acknowledgements leave users unsure whether input was saved and make the dialog feel abrupt; overused ones sound robotic. — [Google, Acknowledgements](https://developers.google.com/assistant/conversation-design/acknowledgements)
- "Ask whether a user would want to wait to hear the action confirmed." — [Alexa, Dialog design](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac)
- For smart-home commands, the very brief confirmation was the most preferred style; minimal confirmations took 40% of the speaking time of full sentences. — [Haas et al. 2022](https://www.uni-ulm.de/fileadmin/website_uni_ulm/iui.inst.100/1-hci/hci-paper/2022/CHI2022_Keep_it_short.pdf)
- Fillers help perceived waiting at about 4 s or more, and exaggerated fillers on fast responses may seem rushed. — [arXiv 2507.22352](https://arxiv.org/html/2507.22352v1)

### Inferences (decision rule for Katniss)
- **Zero acknowledgement** when:
  - the fast path answers locally in under a second ("What's my timer at?" → "Twelve minutes left.");
  - the result appears on screen right away (panel or Island shows it);
  - the person is in a rapid run of commands;
  - the request is a stop/cancel or barge-in.
- **Short topical acknowledgement** (1 to 3 words, ideally naming the object), said at once, when:
  - the model or tool round-trip will take more than about 1 to 2 s;
  - the request has a parameter worth confirming implicitly ("Jazer's DMs…", "This sprint…").
- **Commitment with a time frame** when work will take more than about 10 s: "That's a few searches. Give me a moment." Then one progress line only if it actually runs long.
- **Explicit confirmation** only for outside, destructive or system actions, which Katniss already enforces. Make the read-back carry the most error-prone parameter and accept a one-step correction.
- **The "said before the model replies" problem:** a keyword-chosen acknowledgement is spoken before she knows the answer, so it can only be generic or topical. Better options:
  - Make it topical from the parsed request ("Your todos." rather than "Checking your todos.").
  - Skip it whenever the expected latency is short.
  - Let the model's first spoken line carry the grounding instead, and keep the local acknowledgement to a non-committal token ("Mm.", "Sure.", "One sec.") picked without repeating the last few.
- **Human executive-assistant and call-center style** (practitioner convention, not from a source read this session):
  - Confirm with the object and the outcome, not with process: "Sent." / "Booked for 3." / "Moved to Thursday."
  - Report exceptions rather than successes: "All done, except the Jira one, which needs a reviewer."
  - Close the loop unprompted when something finishes later.
  - Ask one question at a time, offering the likely default: "Same time as last week?"

### Gaps
- I found no primary source on executive-assistant or call-center phrasing best practice in the call budget. The patterns above are inferred, labelled as convention, and should be treated as design judgment.

---

## 5. Concrete example library (calm, direct, warm-dry; no product names; no exclamation marks)

### Takeaway
Organize variants by situation and by structural slot, so that variation comes mostly from content and structure. A persona "constants" list keeps her one person.

### Cited Findings
- The device distinctions underlying the library (acknowledgement versus discourse marker versus implicit confirmation; "Okay, then" or "No problem" after a refusal; vary "done") come from [Google, Acknowledgements](https://developers.google.com/assistant/conversation-design/acknowledgements), [Google, Discourse markers](https://developers.google.com/assistant/conversation-design/discourse-markers) and [Google, Confirmations](https://developers.google.com/assistant/conversation-design/confirmations?hl=en).
- Short re-prompts that reuse the original structure ("And what size?") and summary-then-next ("…, got it. What…?") come from [Alexa, Dialog design](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac).
- The fallback-with-alternative pattern for errors comes from [Alexa, Dialog design](https://developer.amazon.com/en-US/alexa/alexa-haus/dialogs-for-ac).

### Inferences (the library itself is design work, not sourced fact)

**Persona constants (never vary)**
- Length: at most 1 to 3 sentences spoken. Lead with the answer, then the one detail that matters.
- Prosody and wording: calm, falling intonation. No "Great!", "Awesome", "Absolutely", "Happy to help", or exclamation marks.
- The same names for the same things. Mirror the person's term when they use one.
- Honest hedges in plain words ("I think", "I'm not sure", "I only see…"). No apologies for things that aren't failures.
- Yes/no asks end in a short verb question: "Send it?", "Move it?", "Delete it?"

**A. Acknowledgements (before work starts).** There are three slots; choose by expected latency and never repeat the last two used.
- Slot 0, nothing: just answer. Use this often.
- Slot 1, neutral token: "Sure." / "Mm-hm." / "Yep." / "Okay." / "One sec." / "Let me look." / "Alright."
- Slot 2, topical (names the object; implicit confirmation):
  - Todos: "Your todos." / "Today's list…" / "Let's see what's open."
  - Jira: "This sprint…" / "Your Jira tickets…" / "Checking PAY-142."
  - Slack: "Jazer's DMs…" / "Searching Slack for the invoice thread."
  - Memory: "What we decided on caching… one moment." / "Looking back through last week."
  - Mail: "Your inbox…" / "Mail from Pia…"
- Second or later request in a run: no token. Use a joining marker on the answer instead ("And for tomorrow, two.").
- Same request repeated: "Still the same three." / "Nothing new since this morning." / "Checked again; no change."

**B. Progress updates (only when work runs long; one line per group of tool calls; each line says something new)**
- Say what she is doing in the person's terms, not as tool names: "Found the thread; reading it now." / "Two of the three repos done." / "Jira's slow today; still waiting on it."
- Say where she has got to, or narrow down: "Nothing in Slack. Trying mail." / "That's the March one. Checking if there's a later version."
- Second update on a long job: "Almost there." / "Last step." / "Still going; maybe twenty more seconds."
- Avoid: repeating the acknowledgement, "Still working on it" twice, and progress lines for work under about 3 s.

**C. Answers (lead with the result; a count or the key fact first; one supporting detail)**
- "Three todos today. The review for Ana is the one due." / "You've got three. The urgent one is Ana's review."
- "Two tickets in review, one blocked: PAY-142, waiting on the API change."
- "Yes, you decided on Redis, in Tuesday's sync with Jazer."
- "You logged six hours yesterday, mostly on the billing work."
- Nothing found: "Nothing on that in Slack or mail." / "I don't see it. Was it a call, maybe?" / "No match for 'invoice export' this month."
- Unsure: "I think it was Tuesday, but the notes are thin." / "Probably Jazer; the thread doesn't say for sure." / "I'm not certain. Want me to open the meeting notes?"

**D. Clarifying questions (targeted, not "sorry, what?"; offer the likely default; numbered choices only when there are 2 to 4)**
- "Which Jazer: Ali or Stone?" / "Jazer Ali or Jazer Stone?"
- "Today's, or yesterday's?" / "This sprint, or all open ones?"
- Three or more options: "Three match. One, the billing epic. Two, the invoices bug. Three, the export task. Which one?" (The overview count comes first, per Google's list guidance.)
- Default offered: "Same message as last time?" / "To the team channel, like usual?"
- After an under-answer, reuse the structure shortened: "And which day?" / "And to whom?"

**E. Confirmations of outside or destructive actions (read back the risky parameter; end with a short verb question; vary the framing, never the decision)**
- "I'll send Jazer yesterday's Daybook. Send it?" / "Yesterday's Daybook to Jazer. Send?" / "This goes to Jazer: yesterday's Daybook. Okay to send?"
- "Move PAY-142 to Done?" / "That closes PAY-142. Go ahead?"
- "Delete the 3 pm time entry, forty minutes on billing?" / "Remove forty minutes from billing at 3? Delete it?"
- After yes: "Sent." / "Done; it's in Jazer's DMs." / "Moved." / "Gone. Say undo if that was wrong." (vary among these)
- After no ("Okay, then"-style, never "Got it"): "Okay, not sending." / "Left as a draft." / "Fine, it stays where it is."
- One-step correction: Person: "No, to Pia." Katniss: "Pia, then. Send it?"

**F. Local changes done (implicit confirmation of action: what plus where; vary)**
- "Added to today." / "On your list for Friday." / "Timer's running: forty-five minutes." / "Snoozed till Monday." / "Logged, two hours on PAY-142."
- In a run: "Done." / "And that one." / "Both added."

**G. Refusals and limits (no apology theatre; say the limit once, offer what she can do)**
- "I can't send that myself, but it's ready for you to confirm."
- "I can't see your calendar. I can check the meeting notes instead."
- "That's switched off in settings, so I can't read Slack right now."
- "I won't delete the vault notes, but I can list them for you."
- Prefaced, as dispreferred turns are in conversation: "Not that one. I can only change your own todos."

**H. Errors (say what failed in words; say whether she retried; one next step)**
- "Jira isn't answering. Try again in a minute, or I'll keep the change ready."
- "That didn't go through; the connection dropped. Want me to retry?"
- "I didn't catch the name. Who's it for?" (targeted repair, not "Sorry, I didn't understand.")
- "Something went wrong on my side. Nothing was sent."
- Misheard and corrected: "Ah, Pia. Got it." Then continue; don't re-explain.

**I. Closings (only when there's a natural end; otherwise just stop)**
- Usually nothing; the answer is the end.
- When something is pending: "I'll tell you when the backfill finishes." / "The draft's waiting whenever you want it."
- Session end, end of day: "That's everything open. Good night." / "Nothing else pressing." / "Clear for now."
- Avoid "Anything else?" after every turn. Offer a related next step only after the goal is complete, and rarely: "Want me to log the time too?"

**Variation mechanics (implementation)**
- Keep a per-slot history (last N phrases for each slot: ack, done, not-found, confirm-framing, after-no). Exclude those from the next pick, and include "nothing" as a weighted option.
- Generate variety from content first. Name the object, the count, the person, the time. Only then fall back to synonyms.
- Let context pick the slot:
  - expected latency (none / token / topical / commitment);
  - position in the run (first or later);
  - repeated request (report change or no change);
  - bad news (brief preface, no cheerful token);
  - mirror the user's length and terms.
- For model-written lines (progress, answers), state the rules in her instructions rather than examples to copy:
  - "Do not reuse the opening words of your previous spoken line."
  - "Lead with the result."
  - "Name the thing, not the process."
  - "No exclamation marks."
  - "After a 'no', don't say 'got it' or 'sure'."

  When you do include examples, give several varied ones per situation so the model doesn't anchor on one.

### Gaps
- None of the example phrasings were tested with users. They should be validated by listening to them in the TTS voice (Apple's "read it aloud" advice) and by checking the transcripts of real sessions for repeats.
