// Tap to talk (PLAN A33.8): record on the phone, send to the laptop's own ears. A tap starts it (iOS wants a tap for the
// microphone), a second tap sends, a cancel throws it away. iOS asks for the microphone at every getUserMedia in a Home Screen
// app, so the stream is kept for a couple of minutes after a recording (muted: nothing is captured) and let go when the page is
// hidden or the time is up (an iOS web app that keeps it across a relaunch has been reported to fail to record). 16 kHz mono
// s16 through an AudioWorklet, in ~250 ms pieces; MediaRecorder (audio/mp4, AAC) when the worklet can't run; otherwise she says so
// in words and the keyboard's own dictation key (Apple's, not ours) is the way. Nothing here is stored.
import { VOICE } from "./config.js";
import { uuid } from "./util.js";

export const WORDS = {
  denied: "The microphone is blocked for Katniss. Allow it in iOS Settings, then tap the mic again.",
  none: "This phone has no microphone I can use. Type your request instead.",
  unsupported: "This phone can't record inside the app. Type your request, or use the keyboard's dictation key.",
  failed: "I couldn't start the microphone. Type your request, or try again.",
  send: "I couldn't send that recording. Tap the mic and try again.",
  short: "That was too short. Tap the mic, talk, then tap send.",
};

export function micError(e) {
  const name = e && e.name;
  if (name === "NotAllowedError" || name === "SecurityError" || name === "PermissionDeniedError") return { code: "denied", words: WORDS.denied };
  if (name === "NotFoundError" || name === "OverconstrainedError" || name === "DevicesNotFoundError") return { code: "none", words: WORDS.none };
  return { code: "failed", words: WORDS.failed };
}

export function pickRecorderMime(MediaRecorder) {
  if (!MediaRecorder || typeof MediaRecorder.isTypeSupported !== "function") return null;
  return ["audio/mp4", "audio/webm;codecs=opus", "audio/webm"].find((m) => MediaRecorder.isTypeSupported(m)) || null;
}

const concat = (parts) => {
  const out = new Int16Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
};

export function createVoice({ api, env, onState = () => {}, onLevel = () => {}, now = () => Date.now(), makeId = uuid, setTimer = setTimeout, clearTimer = clearTimeout }) {
  const v = { state: "idle", error: null, startedAt: 0, turn: null };
  const set = (state, error = null) => {
    v.state = state;
    v.error = error;
    onState(v.state, v.error);
  };

  let stream = null;
  let ctx = null;
  let node = null;
  let recorder = null;
  let mode = null; // "pcm" | "recorder"
  let mime = "";
  let seq = 0;
  let pending = []; // Int16Array parts waiting to make a chunk (pcm mode)
  let pendingSamples = 0;
  let uploads = Promise.resolve();
  let uploadError = null;
  let maxTimer = null;
  let aborted = false;
  let finishing = null;
  let lastLevel = 0;

  const chunkSamples = Math.round((VOICE.sampleRate * VOICE.chunkMs) / 1000);

  function upload(body, { final = false, cancel = false } = {}) {
    const mySeq = seq++;
    const turn = v.turn;
    uploads = uploads.then(async () => {
      if (uploadError && !cancel) return null;
      try {
        return await api.voice({ turn, seq: mySeq, final, cancel, mime, body });
      } catch (e) {
        uploadError = e;
        return null;
      }
    });
    return uploads;
  }

  let warmTimer = null;
  // The stream is let go: the microphone's indicator goes out and the next tap asks iOS again.
  function releaseStream() {
    if (warmTimer) clearTimer(warmTimer);
    warmTimer = null;
    try {
      if (stream) for (const t of stream.getTracks()) t.stop();
    } catch {}
    stream = null;
  }
  // A recording is over: the worklet and the audio context go, the stream stays (muted) for `warmMs` so the next tap does not ask again.
  function endRecording({ keep = true } = {}) {
    try {
      if (node) {
        node.port.postMessage("stop");
        node.disconnect();
      }
    } catch {}
    try {
      if (ctx && ctx.state !== "closed") ctx.close();
    } catch {}
    ctx = node = null;
    if (maxTimer) clearTimer(maxTimer);
    maxTimer = null;
    if (!keep || !stream) return releaseStream();
    try {
      for (const t of stream.getTracks()) t.enabled = false;
    } catch {}
    if (warmTimer) clearTimer(warmTimer);
    warmTimer = setTimer(releaseStream, VOICE.warmMs);
  }
  const stopTracks = () => endRecording({ keep: false });

  async function openPcm() {
    if (!env.AudioContext || !env.AudioWorkletNode) throw new Error("no worklet");
    if (!ctx) ctx = new env.AudioContext();
    if (!ctx.audioWorklet) throw new Error("no worklet");
    await ctx.audioWorklet.addModule(env.workletUrl);
    const src = ctx.createMediaStreamSource(stream);
    node = new env.AudioWorkletNode(ctx, "katniss-pcm", { processorOptions: { rate: VOICE.sampleRate } });
    node.port.onmessage = (e) => {
      if (aborted || !e.data) return;
      const pcm = new Int16Array(e.data.pcm);
      pending.push(pcm);
      pendingSamples += pcm.length;
      const t = now();
      if (t - lastLevel >= VOICE.levelMs) {
        lastLevel = t;
        onLevel(Math.min(1, (e.data.level || 0) * 4));
      }
      if (pendingSamples >= chunkSamples) {
        upload(concat(pending).buffer);
        pending = [];
        pendingSamples = 0;
      }
    };
    const mute = ctx.createGain();
    mute.gain.value = 0;
    src.connect(node);
    node.connect(mute);
    mute.connect(ctx.destination);
    if (ctx.state === "suspended" && ctx.resume) await ctx.resume();
    mode = "pcm";
    mime = `audio/L16;rate=${VOICE.sampleRate};channels=1`;
  }

  function openRecorder() {
    const m = pickRecorderMime(env.MediaRecorder);
    if (!m) throw new Error("no recorder");
    recorder = new env.MediaRecorder(stream, { mimeType: m });
    mode = "recorder";
    mime = m;
    recorder.ondataavailable = (e) => {
      if (!aborted && e.data && e.data.size) upload(e.data);
    };
    recorder.start(VOICE.chunkMs);
  }

  const api_ = {
    get state() {
      return v.state;
    },
    get error() {
      return v.error;
    },
    elapsed: () => (v.state === "listening" ? now() - v.startedAt : 0),

    // The press (a user gesture). Resolves once she is listening, or with {error}.
    async start() {
      if (v.state !== "idle" && v.state !== "error") return { error: { code: "busy", words: "" } };
      set("starting");
      aborted = false;
      seq = 0;
      pending = [];
      pendingSamples = 0;
      uploadError = null;
      uploads = Promise.resolve();
      v.turn = makeId();
      if (!env.mediaDevices || !env.mediaDevices.getUserMedia) {
        const error = { code: "unsupported", words: WORDS.unsupported };
        set("error", error);
        return { error };
      }
      // iOS lets an AudioContext start only inside the gesture that made it, and the microphone prompt is awaited
      // below: so it is made (and resumed) here, first. (Unverified on a real iPhone: spike P2.)
      try {
        if (env.AudioContext && env.AudioWorkletNode) {
          ctx = new env.AudioContext();
          if (ctx.resume) ctx.resume().catch(() => {});
        }
      } catch {
        ctx = null;
      }
      if (warmTimer) clearTimer(warmTimer);
      warmTimer = null;
      const live = stream && stream.getTracks().length > 0 && stream.getTracks().every((t) => t.readyState !== "ended");
      if (live) {
        for (const t of stream.getTracks()) t.enabled = true;
      } else {
        stream = null;
        try {
          stream = await env.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
        } catch (e) {
          stopTracks();
          const error = micError(e);
          set("error", error);
          return { error };
        }
      }
      if (aborted) {
        stopTracks();
        return { error: { code: "cancelled", words: "" } };
      }
      try {
        try {
          await openPcm();
        } catch {
          stopWorklet();
          openRecorder();
        }
      } catch {
        stopTracks();
        const error = { code: "unsupported", words: WORDS.unsupported };
        set("error", error);
        return { error };
      }
      v.startedAt = now();
      set("listening");
      maxTimer = setTimer(() => api_.finish(), VOICE.maxMs);
      return { ok: true };
    },

    // Release: send what was said. Resolves {turn, topic} from the laptop, or {error}.
    finish() {
      if (finishing) return finishing;
      if (v.state !== "listening") return Promise.resolve({ error: { code: "idle", words: "" } });
      const heldFor = now() - v.startedAt;
      finishing = (async () => {
        set("sending");
        if (mode === "recorder" && recorder) {
          await new Promise((res) => {
            recorder.onstop = res;
            try {
              recorder.stop();
            } catch {
              res();
            }
          });
        } else if (pending.length) {
          upload(concat(pending).buffer);
          pending = [];
        }
        endRecording();
        recorder = null;
        if (heldFor < 300) {
          await upload(new ArrayBuffer(0), { cancel: true });
          set("idle");
          return { error: { code: "short", words: WORDS.short } };
        }
        const reply = await upload(new ArrayBuffer(0), { final: true });
        await uploads;
        if (uploadError || !reply || reply.ok === false) {
          const reach = uploadError && uploadError.kind;
          const error = reply && reply.ok === false && reply.error ? { code: reply.error.code, words: reply.error.message, reason: reply.error.reason } : { code: reach || "send", words: WORDS.send, reach };
          set("error", error);
          return { error };
        }
        set("idle");
        return { turn: reply.turn, topic: reply.topic, id: v.turn };
      })().finally(() => {
        finishing = null;
      });
      return finishing;
    },

    // Slide left: throw it away; the laptop is told so it can drop what it began to hear.
    async cancel() {
      if (v.state !== "listening" && v.state !== "starting") return;
      aborted = true;
      if (recorder) {
        try {
          recorder.ondataavailable = null;
          recorder.stop();
        } catch {}
        recorder = null;
      }
      const wasListening = v.state === "listening";
      endRecording();
      pending = [];
      set("idle");
      if (wasListening) await upload(new ArrayBuffer(0), { cancel: true });
    },
    clearError() {
      if (v.state === "error") set("idle");
    },
    // The page is hidden (iOS may suspend it): let the microphone go at once, whatever the idle time left.
    release() {
      if (v.state === "listening") return;
      releaseStream();
    },
    get warm() {
      return !!stream;
    },
  };

  function stopWorklet() {
    try {
      if (node) node.disconnect();
    } catch {}
    try {
      if (ctx && ctx.state !== "closed") ctx.close();
    } catch {}
    node = ctx = null;
  }

  return api_;
}
