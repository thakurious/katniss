// Behaviour constants of the phone app: protocol and timing facts, not styling (colours, sizes and animation
// durations come from tokens.css; scripts/ds-lint.py lets numbers live here and only here).

export const PROTOCOL = 1; // GET /v1/hello's `protocol`
export const CHIP_MARGIN = 12; // px of room kept beside the chosen topic chip when it is scrolled into view
export const STATE_SHARE_MS = 1000; // asks for the laptop's picture within this long of each other share one answer

// Hold to talk (PLAN A33.8): up to 60 s, ~250 ms chunks, 16 kHz mono s16.
export const VOICE = {
  maxMs: 60_000,
  chunkMs: 250,
  sampleRate: 16_000,
  tapMs: 250, // a press shorter than this latches the recording on until the next tap (VoiceOver, one hand)
  cancelDrag: 80, // px of sliding left that cancels
  levelMs: 50, // her light follows the level this often
  tickMs: 1000, // the listening timer
  warmMs: 120_000, // the microphone stays open (muted) this long after a recording, so iOS asks for it once, not at every tap
};

// Slide to confirm (A33.4): the thumb has to get this far along the track (0..1), or it springs back.
export const SLIDE = { threshold: 0.96, steps: 100, maxJump: 35, key: 20 }; // a jump bigger than maxJump (a tap on the track) is not a slide

// The event stream (A33.5): a ping every 20 s from the gateway; silence for twice that is a dead connection.
export const STREAM = {
  pingMs: 20_000,
  deadAfterMs: 45_000,
  backoffMs: [500, 1000, 2000, 5000, 10_000],
};

// Requests: a dropped connection is retried once with the same Idempotency-Key (V7), never queued.
export const REQUEST = { timeoutMs: 15_000, retries: 1, retryDelayMs: 400 };

// A swipe on the deck flips a card when the finger went this far (a fraction of the card's width).
export const SWIPE = { flip: 0.22, lock: 12 }; // lock: px of sideways travel before the page stops scrolling it

// Toasts (design/system/03-motion): success 2 s, with Undo or a failure 6 s.
export const TOAST = { okMs: 2000, longMs: 6000 };

// A local change can be undone for 30 s (V6).
export const UNDO_MS = 30_000;

// A push's line is at most 90 characters (A33.7).
export const PUSH_LINE_MAX = 90;

// What the laptop is called when the gateway is silent (A33.9).
export const OFFLINE_AFTER_FAILURES = 1;

export const ITEM_ID = /^[A-Za-z0-9_-]{1,64}$/;
