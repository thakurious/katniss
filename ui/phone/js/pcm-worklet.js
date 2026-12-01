// AudioWorklet processor for hold to talk (PLAN A33.8): takes the microphone at whatever rate the phone runs
// (44.1 or 48 kHz) and hands the page 16 kHz mono signed 16-bit PCM in small pieces, with the level for her light.
// A classic script: it runs in the worklet's own scope, and scripts under test load it with a fake scope.

class Resampler {
  // Box-filter resampling, streaming: every output sample is the mean of `inRate / outRate` input samples.
  constructor(inRate, outRate) {
    this.ratio = inRate / outRate;
    this.room = this.ratio;
    this.acc = 0;
  }

  process(input) {
    const out = [];
    for (let i = 0; i < input.length; i++) {
      const x = input[i];
      let w = 1;
      while (w > 1e-9) {
        const take = Math.min(w, this.room);
        this.acc += x * take;
        this.room -= take;
        w -= take;
        if (this.room <= 1e-9) {
          out.push(this.acc / this.ratio);
          this.acc = 0;
          this.room = this.ratio;
        }
      }
    }
    return Float32Array.from(out);
  }
}

function toS16(floats) {
  const out = new Int16Array(floats.length);
  for (let i = 0; i < floats.length; i++) {
    const v = Math.max(-1, Math.min(1, floats[i]));
    out[i] = Math.round(v < 0 ? v * 32768 : v * 32767);
  }
  return out;
}

function rms(floats) {
  if (!floats.length) return 0;
  let s = 0;
  for (let i = 0; i < floats.length; i++) s += floats[i] * floats[i];
  return Math.sqrt(s / floats.length);
}

if (typeof registerProcessor === "function") {
  registerProcessor(
    "katniss-pcm",
    class extends AudioWorkletProcessor {
      constructor(options) {
        super();
        const opts = (options && options.processorOptions) || {};
        this.resampler = new Resampler(sampleRate, opts.rate || 16000);
        this.live = true;
        this.port.onmessage = (e) => {
          if (e.data === "stop") this.live = false;
        };
      }

      process(inputs) {
        if (!this.live) return false;
        const ch = inputs[0] && inputs[0][0];
        if (ch && ch.length) {
          const out = this.resampler.process(ch);
          if (out.length) {
            const pcm = toS16(out);
            this.port.postMessage({ pcm: pcm.buffer, level: rms(out) }, [pcm.buffer]);
          }
        }
        return true;
      }
    },
  );
}
