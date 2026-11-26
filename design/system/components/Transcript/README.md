# Transcript

A meeting's words, by speaker and time.

**Provide:** segments [{t_ms, speaker, speaker_index, text, hit?}].

- Two columns: 44 px mono 11 px `text-tertiary` timestamps (`mm:ss`, `h:mm:ss` past an hour), then text in `body`.
- The speaker's name (12 px semibold, `speaker-1`…`speaker-4`, cycling) is shown above the first segment of a run; following segments of the same speaker drop it.
- Query hits get an `accent-soft` band; ↑↓ in reading mode jump between hits.
- Unnamed voices read "Speaker 2", never a track name ("them").
