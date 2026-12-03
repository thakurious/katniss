// katniss-hear-parakeet: Katniss's ears with Parakeet (D77), kept warm like katniss-hear (D39). NVIDIA Parakeet Unified
// English 0.6B through transcribe.cpp (MIT), Silero VAD trimming the silence first, the names the person says boosted
// from a word list. It speaks the same protocol as katniss-hear, so katnissd drives either one the same way.
//
//   katniss-hear-parakeet <parakeet gguf> <silero vad gguf> [threads] [words file] [doubt below]
//
// Prints "ready\t<load ms>" once loaded. Then, per request on stdin: a 4-byte little-endian sample count n, then n
// 16 kHz mono signed 16-bit samples. The audio never touches the disk. One JSON line answers each request:
//   {"text": "...", "ms": <transcribe ms>, "speech_ms": <ms of speech VAD kept>, "audio_ms": <ms sent>,
//    "segments": [[a,b],...], "doubt": [{"w": "Jazair", "p": 0.81}, ...]}
// An empty "text" with "speech_ms": 0 means VAD heard no speech. A count of 0 ends the helper.
//
// What it does around the model (measured, docs/PROGRESS.md 2026-12-03):
//  - VAD keeps only the speech (200 ms padding, 300 ms minimum silence), as katniss-hear does.
//  - Parakeet drops the last words when audio ends abruptly, so the clip gets 0.5 s of silence before and 1 s after.
//  - The words file (one name or term per line; read again whenever its modification time changes) becomes Parakeet's
//    phrase boosting. It works in this offline mode only; a streaming run ignores it.
//  - Parakeet's token probabilities separate right words from wrong ones far less than whisper's, so "doubt" lists the
//    words whose lowest token is under 0.85 by default (whisper's helper uses 0.5).
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>

#include "transcribe.h"
#include "transcribe/vad.h"

#define RATE 16000
#define MAX_WORDS 200

static double now_ms(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

static void quiet_log(transcribe_log_level level, const char *text, void *user) {
  (void)level, (void)text, (void)user;
}

static void json_str(FILE *f, const char *s) {
  fputc('"', f);
  for (; *s; s++) {
    unsigned char c = (unsigned char)*s;
    if (c == '"' || c == '\\')
      fprintf(f, "\\%c", c);
    else if (c == '\n')
      fputs("\\n", f);
    else if (c < 0x20)
      fprintf(f, "\\u%04x", c);
    else
      fputc(c, f);
  }
  fputc('"', f);
}

static int read_all(void *buf, size_t n) {
  size_t got = 0;
  while (got < n) {
    size_t r = fread((char *)buf + got, 1, n - got, stdin);
    if (r == 0)
      return 0;
    got += r;
  }
  return 1;
}

// The words to boost: one per line, at most MAX_WORDS, reloaded when the file changes.
static char *words_text = NULL;
static const char *words[MAX_WORDS];
static int n_words = 0;
static time_t words_mtime = 0;
static off_t words_size = -1;

static void load_words(const char *path) {
  struct stat st;
  if (!path || !*path)
    return;
  if (stat(path, &st) != 0) {
    if (n_words) {  // the file went away: boost nothing
      free(words_text);
      words_text = NULL;
      n_words = 0;
      words_mtime = 0;
      words_size = -1;
    }
    return;
  }
  if (st.st_mtime == words_mtime && st.st_size == words_size)
    return;
  FILE *f = fopen(path, "rb");
  if (!f)
    return;
  free(words_text);
  words_text = calloc((size_t)st.st_size + 1, 1);
  size_t got = words_text ? fread(words_text, 1, (size_t)st.st_size, f) : 0;
  fclose(f);
  n_words = 0;
  if (!words_text)
    return;
  words_text[got] = 0;
  words_mtime = st.st_mtime;
  words_size = st.st_size;
  for (char *line = strtok(words_text, "\r\n"); line && n_words < MAX_WORDS; line = strtok(NULL, "\r\n")) {
    while (*line == ' ' || *line == '\t')
      line++;
    size_t len = strlen(line);
    while (len && (line[len - 1] == ' ' || line[len - 1] == '\t'))
      line[--len] = 0;
    if (len)
      words[n_words++] = line;
  }
}

int main(int argc, char **argv) {
  if (argc < 3) {
    fprintf(stderr, "usage: katniss-hear-parakeet <model> <vad model> [threads] [words file] [doubt below]\n");
    return 2;
  }
  int threads = argc > 3 ? atoi(argv[3]) : 4;
  const char *words_path = argc > 4 ? argv[4] : NULL;
  double doubt_below = argc > 5 ? atof(argv[5]) : 0.85;
  transcribe_log_set(quiet_log, NULL);
  double t0 = now_ms();
  transcribe_init_backends_default();

  struct transcribe_model_load_params lp;
  transcribe_model_load_params_init(&lp);
  lp.backend = TRANSCRIBE_BACKEND_VULKAN;
  struct transcribe_session_params sp;
  transcribe_session_params_init(&sp);
  sp.n_threads = threads;
  struct transcribe_session *sess = NULL;
  if (transcribe_open(argv[1], &lp, &sp, &sess) != TRANSCRIBE_OK) {
    lp.backend = TRANSCRIBE_BACKEND_CPU;  // no usable GPU: the same model on the CPU
    if (transcribe_open(argv[1], &lp, &sp, &sess) != TRANSCRIBE_OK) {
      fprintf(stderr, "can't load %s\n", argv[1]);
      return 1;
    }
  }
  struct transcribe_model_load_params vlp;
  transcribe_model_load_params_init(&vlp);
  vlp.backend = TRANSCRIBE_BACKEND_CPU;
  struct transcribe_model *vad_model = NULL;
  struct transcribe_vad_session *vad = NULL;
  struct transcribe_vad_session_params vsp;
  transcribe_vad_session_params_init(&vsp);
  vsp.n_threads = 1;
  if (transcribe_model_load_file(argv[2], &vlp, &vad_model) != TRANSCRIBE_OK ||
      transcribe_vad_session_init(vad_model, &vsp, &vad) != TRANSCRIBE_OK) {
    fprintf(stderr, "can't load %s\n", argv[2]);
    return 1;
  }
  printf("ready\t%.0f\n", now_ms() - t0);
  fflush(stdout);

  int16_t *pcm = NULL;
  float *f = NULL, *speech = NULL;
  size_t cap = 0;
  for (;;) {
    uint32_t n = 0;
    if (!read_all(&n, 4) || n == 0)
      break;
    // The top bit asks for the speech detector only: where the speech is, no words (D78: her name listener probes a
    // few seconds of the mic twice a second, and reads only the phrases the detector finds).
    int vad_only = (n & 0x80000000u) != 0;
    n &= 0x7fffffffu;
    if (n == 0)
      continue;
    if (n > 16000u * 120u) {  // more than two minutes: the daemon caps a hold at 60 s
      fprintf(stderr, "too long\n");
      break;
    }
    if (n > cap) {
      cap = n;
      pcm = realloc(pcm, cap * sizeof *pcm);
      f = realloc(f, cap * sizeof *f);
      speech = realloc(speech, (cap + 3 * RATE) * sizeof *speech);  // room for the silence around the speech
      if (!pcm || !f || !speech)
        return 1;
    }
    if (!read_all(pcm, (size_t)n * 2))
      break;
    double t1 = now_ms();
    for (uint32_t i = 0; i < n; i++)
      f[i] = pcm[i] / 32768.0f;
    double audio_ms = n * 1000.0 / RATE;

    // VAD: keep only the speech, with a little padding, end to end.
    struct transcribe_vad_params vp;
    transcribe_vad_params_init(&vp);
    vp.speech_pad_ms = 200;
    vp.min_silence_ms = 300;
    size_t lead = RATE / 2, kept = lead;  // half a second of silence first
    static char seglist[4096];
    seglist[0] = 0;
    int nseg = 0;
    struct transcribe_vad_result vr;
    transcribe_vad_result_init(&vr);
    if (transcribe_vad_run(vad, f, (int)n, &vp) == TRANSCRIBE_OK && transcribe_vad_get_result(vad, &vr) == TRANSCRIBE_OK)
      nseg = vr.n_segments;
    memset(speech, 0, lead * sizeof *speech);
    for (int i = 0; i < nseg; i++) {
      struct transcribe_vad_segment sg;
      transcribe_vad_segment_init(&sg);
      if (transcribe_vad_get_segment(vad, i, &sg) != TRANSCRIBE_OK)
        continue;
      long a = (long)sg.start_sample, b = (long)sg.end_sample;
      if (a < 0)
        a = 0;
      if (b > (long)n)
        b = n;
      if (b > a) {
        memcpy(speech + kept, f + a, (size_t)(b - a) * sizeof *f);
        kept += (size_t)(b - a);
        char one[64];
        snprintf(one, sizeof one, "%s[%.2f,%.2f]", seglist[0] ? "," : "", a / (double)RATE, b / (double)RATE);
        if (strlen(seglist) + strlen(one) + 1 < sizeof seglist)
          strcat(seglist, one);
      }
    }
    size_t speech_n = kept - lead;
    double speech_ms = speech_n * 1000.0 / RATE;
    if (vad_only || speech_n < RATE / 5) {  // a probe, or under 0.2 s of speech: nothing was said
      printf("{\"text\":\"\",\"ms\":%.0f,\"speech_ms\":%.0f,\"audio_ms\":%.0f,\"segments\":[%s],\"doubt\":[]}\n",
             now_ms() - t1, speech_ms, audio_ms, seglist);
      fflush(stdout);
      continue;
    }
    // A second of silence after: Parakeet drops its last words when the audio stops mid-sound.
    memset(speech + kept, 0, RATE * sizeof *speech);
    kept += RATE;

    load_words(words_path);
    struct transcribe_run_params rp;
    transcribe_run_params_init(&rp);
    rp.timestamps = TRANSCRIBE_TIMESTAMPS_TOKEN;  // the finest: tokens carry the probabilities, words group them
    rp.language = "en";
    if (n_words) {
      rp.vocabulary = words;
      rp.n_vocabulary = n_words;
    }
    if (transcribe_run(sess, speech, (int)kept, &rp) != TRANSCRIBE_OK) {
      printf("{\"text\":\"\",\"ms\":%.0f,\"speech_ms\":%.0f,\"audio_ms\":%.0f,\"doubt\":[],\"error\":\"parakeet failed\"}\n",
             now_ms() - t1, speech_ms, audio_ms);
      fflush(stdout);
      continue;
    }
    const char *text = transcribe_full_text(sess);
    if (!text)
      text = "";
    while (*text == ' ')
      text++;
    printf("{\"text\":");
    json_str(stdout, text);
    printf(",\"ms\":%.0f,\"speech_ms\":%.0f,\"audio_ms\":%.0f,\"segments\":[%s],\"doubt\":[", now_ms() - t1, speech_ms,
           audio_ms, seglist);
    // The words it was least sure of: each word's probability is its lowest token's.
    int first = 1;
    int nw = transcribe_n_words(sess);
    for (int i = 0; i < nw; i++) {
      struct transcribe_word w;
      transcribe_word_init(&w);
      if (transcribe_get_word(sess, i, &w) != TRANSCRIBE_OK || !w.text)
        continue;
      float wp = 1.0f;
      for (int k = 0; k < w.n_tokens; k++) {
        struct transcribe_token tk;
        transcribe_token_init(&tk);
        if (transcribe_get_token(sess, w.first_token + k, &tk) == TRANSCRIBE_OK && !isnan(tk.p) && tk.p < wp)
          wp = tk.p;
      }
      if (wp < doubt_below) {
        const char *s = w.text;
        while (*s == ' ')
          s++;
        if (!first)
          putchar(',');
        printf("{\"w\":");
        json_str(stdout, s);
        printf(",\"p\":%.2f}", wp);
        first = 0;
      }
    }
    printf("]}\n");
    fflush(stdout);
  }
  transcribe_vad_session_free(vad);
  transcribe_model_free(vad_model);
  transcribe_session_free(sess);
  free(pcm);
  free(f);
  free(speech);
  free(words_text);
  return 0;
}
