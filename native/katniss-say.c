/* katniss-say: a warm Supertonic or Pocket voice for Katniss (stage 1 of docs/research/making-katniss-sound-human).
 *
 * The sherpa-onnx offline TTS binary loads its models for every line (about 2-2.5 s here), past the ~0.7 s where
 * silence starts to read as trouble. This keeps them loaded and speaks one line per stdin line, with the same
 * protocol as katniss-tts (native/katniss-tts.cpp), so katnissd's voice_warm drives either:
 *   READY <ms> <sample_rate>   on stderr after loading
 *   FIRST <ms>                 when a line's first audio is ready
 *   DONE <ms> <audio_s>        when the line is finished
 * With <out> "-", each line's audio goes to stdout as it is made: chunks of mono f32le at <sample_rate>, each after its
 * length in bytes (u32 LE), and a zero length after every line. SIGUSR1 stops the line being spoken. A line
 * "@<take>\t<text>" is spoken as <text> (these voices have no emotion bank: the take is ignored).
 *
 *   katniss-say supertonic <model_dir> <style_id> <out> [threads]
 *   katniss-say pocket <model_dir> <reference.wav> <out> [threads]
 *
 * Built against the sherpa-onnx C API in ~/.local/share/katniss/tts/lib (D21's library, the build with TTS, installed
 * by native/tts.sh): no new dependency.
 */
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "sherpa-onnx/c-api/c-api.h"

static volatile sig_atomic_t g_stop = 0;
static void on_usr1(int s) { (void)s; g_stop = 1; }

static long ms_since(const struct timespec *t0) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (t.tv_sec - t0->tv_sec) * 1000 + (t.tv_nsec - t0->tv_nsec) / 1000000;
}

struct line_state {
  struct timespec t0;
  int first;
  int pcm;
};

static void put_u32(uint32_t v) { fwrite(&v, 4, 1, stdout); }

static int32_t on_audio(const float *samples, int32_t n, float p, void *arg) {
  (void)p;
  struct line_state *s = (struct line_state *)arg;
  if (s->first && n > 0) {
    fprintf(stderr, "FIRST %ld\n", ms_since(&s->t0));
    s->first = 0;
  }
  if (s->pcm && n > 0) {
    put_u32((uint32_t)n * 4);
    fwrite(samples, 4, (size_t)n, stdout);
    fflush(stdout);
  }
  return g_stop ? 0 : 1;
}

static char *path(const char *dir, const char *file) {
  size_t n = strlen(dir) + strlen(file) + 2;
  char *p = malloc(n);
  snprintf(p, n, "%s/%s", dir, file);
  return p;
}

int main(int argc, char **argv) {
  signal(SIGUSR1, on_usr1);
  if (argc < 5) {
    fprintf(stderr, "usage: %s supertonic <model_dir> <style_id> <out> [threads]\n"
                    "       %s pocket <model_dir> <reference.wav> <out> [threads]\n", argv[0], argv[0]);
    return 2;
  }
  struct timespec t0;
  clock_gettime(CLOCK_MONOTONIC, &t0);
  const char *engine = argv[1], *dir = argv[2], *voice = argv[3], *out = argv[4];
  int threads = argc > 5 ? atoi(argv[5]) : 2;
  SherpaOnnxOfflineTtsConfig cfg;
  memset(&cfg, 0, sizeof(cfg));
  cfg.model.num_threads = threads;
  cfg.model.provider = "cpu";
  cfg.max_num_sentences = 1;
  int sid = 0;
  const SherpaOnnxWave *ref = NULL;
  if (strcmp(engine, "supertonic") == 0) {
    cfg.model.supertonic.duration_predictor = path(dir, "duration_predictor.int8.onnx");
    cfg.model.supertonic.text_encoder = path(dir, "text_encoder.int8.onnx");
    cfg.model.supertonic.vector_estimator = path(dir, "vector_estimator.int8.onnx");
    cfg.model.supertonic.vocoder = path(dir, "vocoder.int8.onnx");
    cfg.model.supertonic.tts_json = path(dir, "tts.json");
    cfg.model.supertonic.unicode_indexer = path(dir, "unicode_indexer.bin");
    cfg.model.supertonic.voice_style = path(dir, "voice.bin");
    sid = atoi(voice);
  } else if (strcmp(engine, "pocket") == 0) {
    cfg.model.pocket.lm_flow = path(dir, "lm_flow.int8.onnx");
    cfg.model.pocket.lm_main = path(dir, "lm_main.int8.onnx");
    cfg.model.pocket.encoder = path(dir, "encoder.onnx");
    cfg.model.pocket.decoder = path(dir, "decoder.int8.onnx");
    cfg.model.pocket.text_conditioner = path(dir, "text_conditioner.onnx");
    cfg.model.pocket.vocab_json = path(dir, "vocab.json");
    cfg.model.pocket.token_scores_json = path(dir, "token_scores.json");
    cfg.model.pocket.voice_embedding_cache_capacity = 4;
    ref = SherpaOnnxReadWave(voice);
    if (!ref) {
      fprintf(stderr, "ERROR can't read %s\n", voice);
      return 1;
    }
  } else {
    fprintf(stderr, "ERROR unknown engine %s\n", engine);
    return 2;
  }
  const SherpaOnnxOfflineTts *tts = SherpaOnnxCreateOfflineTts(&cfg);
  if (!tts) {
    fprintf(stderr, "ERROR the voice didn't load\n");
    return 1;
  }
  SherpaOnnxGenerationConfig gen;
  memset(&gen, 0, sizeof(gen));
  gen.sid = sid;
  gen.speed = 1.0f;
  gen.silence_scale = 0.2f;
  gen.extra = "{\"lang\": \"en\"}";
  if (ref) {
    gen.reference_audio = ref->samples;
    gen.reference_audio_len = ref->num_samples;
    gen.reference_sample_rate = ref->sample_rate;
  }
  int rate = SherpaOnnxOfflineTtsSampleRate(tts);
  /* Warm the graphs once, so the first real line pays no first-run cost. */
  const SherpaOnnxGeneratedAudio *w = SherpaOnnxOfflineTtsGenerateWithConfig(tts, "Ready.", &gen, NULL, NULL);
  if (w) SherpaOnnxDestroyOfflineTtsGeneratedAudio(w);
  fprintf(stderr, "READY %ld %d\n", ms_since(&t0), rate);
  const int pcm = strcmp(out, "-") == 0;
  char buf[8192];
  int n = 0;
  while (fgets(buf, sizeof(buf), stdin)) {
    size_t len = strcspn(buf, "\r\n");
    buf[len] = 0;
    if (len == 0) continue;
    if (strcmp(buf, "exit") == 0) break;
    char *text = buf;
    if (text[0] == '@') {
      char *tab = strchr(text, '\t');
      if (tab) text = tab + 1;
    }
    struct line_state s = {.first = 1, .pcm = pcm};
    clock_gettime(CLOCK_MONOTONIC, &s.t0);
    g_stop = 0;
    const SherpaOnnxGeneratedAudio *a = SherpaOnnxOfflineTtsGenerateWithConfig(tts, text, &gen, on_audio, &s);
    if (a && s.first && a->n > 0 && !g_stop) {
      /* No progress callback came: the whole line at once. */
      fprintf(stderr, "FIRST %ld\n", ms_since(&s.t0));
      if (pcm) {
        put_u32((uint32_t)a->n * 4);
        fwrite(a->samples, 4, (size_t)a->n, stdout);
      }
    }
    if (pcm) {
      put_u32(0);
      fflush(stdout);
    }
    if (!a) {
      if (!g_stop) fprintf(stderr, "ERROR the line didn't render\n");
      continue;
    }
    if (!pcm) {
      char name[4096];
      snprintf(name, sizeof(name), "%s%d.wav", out, n++);
      SherpaOnnxWriteWave(a->samples, a->n, a->sample_rate, name);
    }
    fprintf(stderr, "DONE %ld %.2f\n", ms_since(&s.t0), (double)a->n / a->sample_rate);
    SherpaOnnxDestroyOfflineTtsGeneratedAudio(a);
  }
  SherpaOnnxDestroyOfflineTts(tts);
  return 0;
}
