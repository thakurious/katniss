// katniss-hear: Katniss's ears, kept warm (PLAN A17.4, D39). whisper large-v3-turbo, English, the window cut to the
// clip, no prompt, Silero VAD trimming the silence first; the loops whisper makes without a prompt are cut at the
// source (max ~6 tokens a second of speech + 16, one segment). Loaded once when the talk key goes down; katnissd ends
// it after five idle minutes, which returns the memory (D4 in spirit).
//
//   katniss-hear <ggml model> <silero vad model> [threads]
//
// Prints "ready\t<load ms>" once loaded. Then, per request on stdin: a 4-byte little-endian sample count n, then n
// 16 kHz mono signed 16-bit samples. The audio never touches the disk. One JSON line answers each request:
//   {"text": "...", "ms": <transcribe ms>, "speech_ms": <ms of speech VAD kept>, "audio_ms": <ms sent>,
//    "doubt": [{"w": "Jazair", "p": 0.41}, ...]}   (words whisper was least sure of, for her doubt, A17.11 part 1)
// An empty "text" with "speech_ms": 0 means VAD heard no speech. A count of 0 ends the helper.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "whisper.h"

static double now_ms(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

static void quiet_log(enum ggml_log_level level, const char *text, void *user) {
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

int main(int argc, char **argv) {
  if (argc < 3) {
    fprintf(stderr, "usage: katniss-hear <model> <vad model> [threads]\n");
    return 2;
  }
  int threads = argc > 3 ? atoi(argv[3]) : 4;
  whisper_log_set(quiet_log, NULL);
  double t0 = now_ms();
  struct whisper_context_params cp = whisper_context_default_params();
  cp.use_gpu = 1;
  struct whisper_context *ctx = whisper_init_from_file_with_params(argv[1], cp);
  if (!ctx) {
    fprintf(stderr, "can't load %s\n", argv[1]);
    return 1;
  }
  struct whisper_vad_context_params vcp = whisper_vad_default_context_params();
  vcp.n_threads = 1;
  vcp.use_gpu = 0;
  struct whisper_vad_context *vad = whisper_vad_init_from_file_with_params(argv[2], vcp);
  if (!vad) {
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
    if (n > 16000u * 120u) {  // more than two minutes: the daemon caps a hold at 60 s
      fprintf(stderr, "too long\n");
      break;
    }
    if (n > cap) {
      cap = n;
      pcm = realloc(pcm, cap * sizeof *pcm);
      f = realloc(f, cap * sizeof *f);
      speech = realloc(speech, cap * sizeof *speech);
      if (!pcm || !f || !speech)
        return 1;
    }
    if (!read_all(pcm, (size_t)n * 2))
      break;
    double t1 = now_ms();
    for (uint32_t i = 0; i < n; i++)
      f[i] = pcm[i] / 32768.0f;

    // VAD: keep only the speech, with a little padding, end to end.
    struct whisper_vad_params vp = whisper_vad_default_params();
    vp.speech_pad_ms = 200;
    vp.min_silence_duration_ms = 300;
    size_t kept = 0;
    static char seglist[4096];
    seglist[0] = 0;
    struct whisper_vad_segments *segs = whisper_vad_segments_from_samples(vad, vp, f, (int)n);
    int nseg = segs ? whisper_vad_segments_n_segments(segs) : 0;
    for (int i = 0; i < nseg; i++) {
      long a = lroundf(whisper_vad_segments_get_segment_t0(segs, i) / 100.0f * WHISPER_SAMPLE_RATE);
      long b = lroundf(whisper_vad_segments_get_segment_t1(segs, i) / 100.0f * WHISPER_SAMPLE_RATE);
      if (a < 0)
        a = 0;
      if (b > (long)n)
        b = n;
      if (b > a) {
        memcpy(speech + kept, f + a, (size_t)(b - a) * sizeof *f);
        kept += (size_t)(b - a);
        char one[64];
        snprintf(one, sizeof one, "%s[%.2f,%.2f]", seglist[0] ? "," : "", a / (double)WHISPER_SAMPLE_RATE,
                 b / (double)WHISPER_SAMPLE_RATE);
        if (strlen(seglist) + strlen(one) + 1 < sizeof seglist)
          strcat(seglist, one);
      }
    }
    if (segs)
      whisper_vad_free_segments(segs);
    double speech_ms = kept * 1000.0 / WHISPER_SAMPLE_RATE;
    if (kept < WHISPER_SAMPLE_RATE / 5) {  // under 0.2 s of speech: nothing was said
      printf("{\"text\":\"\",\"ms\":%.0f,\"speech_ms\":%.0f,\"audio_ms\":%.0f,\"segments\":[%s],\"doubt\":[]}\n",
             now_ms() - t1, speech_ms, n * 1000.0 / WHISPER_SAMPLE_RATE, seglist);
      fflush(stdout);
      continue;
    }
    // whisper wants at least a second.
    while (kept < WHISPER_SAMPLE_RATE + WHISPER_SAMPLE_RATE / 10)
      speech[kept++] = 0.0f;

    double secs = (double)kept / WHISPER_SAMPLE_RATE;
    struct whisper_full_params p = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    p.n_threads = threads;
    p.language = "en";
    p.translate = 0;
    p.no_context = 1;
    p.no_timestamps = 1;
    p.single_segment = 1;
    p.print_progress = 0;
    p.print_realtime = 0;
    p.print_special = 0;
    p.print_timestamps = 0;
    p.suppress_nst = 1;
    // The encoder runs at 50 frames a second; 64 frames of slack (A17.4's measured window).
    int ctx_frames = (int)ceil(secs * 50) + 64;
    p.audio_ctx = ctx_frames > 1500 ? 1500 : ctx_frames;
    p.max_tokens = (int)(secs * 6) + 16;
    if (whisper_full(ctx, p, speech, (int)kept) != 0) {
      printf("{\"text\":\"\",\"ms\":%.0f,\"speech_ms\":%.0f,\"audio_ms\":%.0f,\"doubt\":[],\"error\":\"whisper failed\"}\n",
             now_ms() - t1, speech_ms, n * 1000.0 / WHISPER_SAMPLE_RATE);
      fflush(stdout);
      continue;
    }
    // The text, and the words it was least sure of (each word is its tokens; its probability their lowest).
    static char text[8192];
    text[0] = 0;
    int ns = whisper_full_n_segments(ctx);
    for (int s = 0; s < ns; s++) {
      const char *t = whisper_full_get_segment_text(ctx, s);
      if (strlen(text) + strlen(t) + 1 < sizeof text)
        strcat(text, t);
    }
    const char *trim = text;
    while (*trim == ' ')
      trim++;
    printf("{\"text\":");
    json_str(stdout, trim);
    printf(",\"ms\":%.0f,\"speech_ms\":%.0f,\"audio_ms\":%.0f,\"segments\":[%s],\"doubt\":[", now_ms() - t1,
           speech_ms, n * 1000.0 / WHISPER_SAMPLE_RATE, seglist);
    int first = 1;
    static char word[256];
    float wp = 1.0f;
    word[0] = 0;
    whisper_token eot = whisper_token_eot(ctx);
    for (int s = 0; s < ns; s++) {
      int nt = whisper_full_n_tokens(ctx, s);
      for (int k = 0; k <= nt; k++) {
        const char *tt = "";
        float tp = 1.0f;
        int special = 0;
        if (k < nt) {
          whisper_token_data d = whisper_full_get_token_data(ctx, s, k);
          special = d.id >= eot;
          tt = whisper_full_get_token_text(ctx, s, k);
          tp = d.p;
        }
        if (special)
          continue;
        // A token that starts with a space (or the end) closes the word before it.
        if ((k == nt || tt[0] == ' ') && word[0]) {
          if (wp < 0.5f) {
            if (!first)
              putchar(',');
            printf("{\"w\":");
            json_str(stdout, word[0] == ' ' ? word + 1 : word);
            printf(",\"p\":%.2f}", wp);
            first = 0;
          }
          word[0] = 0;
          wp = 1.0f;
        }
        if (k < nt && strlen(word) + strlen(tt) + 1 < sizeof word) {
          strcat(word, tt);
          if (tp < wp)
            wp = tp;
        }
      }
    }
    printf("]}\n");
    fflush(stdout);
  }
  whisper_vad_free(vad);
  whisper_free(ctx);
  free(pcm);
  free(f);
  free(speech);
  return 0;
}
