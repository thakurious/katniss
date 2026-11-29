/* katniss-wake: listens for her name (PLAN A17.9, D36): sherpa-onnx's open-vocabulary streaming keyword spotter
 * (D21's library) on the CPU, one thread. The audio is 16 kHz mono s16 on stdin (katnissd pipes the default mic
 * into it only while the wake word is on); it lives only in the spotter's stream, a couple of seconds deep, and is
 * never written anywhere.
 *
 *   katniss-wake MODEL_DIR [KEYWORDS_FILE] [THRESHOLD]
 *
 * Prints "ready" once loaded, then one line per detection: "wake\t<keyword>\t<seconds of audio read so far>".
 * Ends at the end of stdin with "done\t<seconds of audio read>\t<cpu seconds used>" (for the cost measurement).
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "sherpa-onnx/c-api/c-api.h"

static char *join(const char *dir, const char *name) {
  size_t n = strlen(dir) + strlen(name) + 2;
  char *p = malloc(n);
  snprintf(p, n, "%s/%s", dir, name);
  return p;
}

int main(int argc, char **argv) {
  if (argc < 2) {
    fprintf(stderr, "usage: katniss-wake MODEL_DIR [KEYWORDS_FILE] [THRESHOLD]\n");
    return 2;
  }
  const char *dir = argv[1];
  SherpaOnnxKeywordSpotterConfig c;
  memset(&c, 0, sizeof c);
  c.feat_config.sample_rate = 16000;
  c.feat_config.feature_dim = 80;
  c.model_config.transducer.encoder = join(dir, "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx");
  c.model_config.transducer.decoder = join(dir, "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx");
  c.model_config.transducer.joiner = join(dir, "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx");
  c.model_config.tokens = join(dir, "tokens.txt");
  c.model_config.provider = "cpu";
  c.model_config.num_threads = 1;
  c.max_active_paths = 4;
  c.num_trailing_blanks = 1;
  c.keywords_score = 1.5f;
  c.keywords_threshold = argc > 3 ? (float)atof(argv[3]) : 0.25f;
  c.keywords_file = argc > 2 ? argv[2] : join(dir, "katniss-keywords.txt");
  const SherpaOnnxKeywordSpotter *kws = SherpaOnnxCreateKeywordSpotter(&c);
  if (!kws) {
    fprintf(stderr, "can't load the keyword spotter from %s\n", dir);
    return 1;
  }
  const SherpaOnnxOnlineStream *st = SherpaOnnxCreateKeywordStream(kws);
  printf("ready\n");
  fflush(stdout);
  enum { BLOCK = 1600 }; /* 100 ms */
  int16_t pcm[BLOCK];
  float f[BLOCK];
  double secs = 0;
  size_t got;
  while ((got = fread(pcm, 2, BLOCK, stdin)) > 0) {
    for (size_t i = 0; i < got; i++)
      f[i] = pcm[i] / 32768.0f;
    SherpaOnnxOnlineStreamAcceptWaveform(st, 16000, f, (int32_t)got);
    secs += got / 16000.0;
    while (SherpaOnnxIsKeywordStreamReady(kws, st)) {
      SherpaOnnxDecodeKeywordStream(kws, st);
      const SherpaOnnxKeywordResult *r = SherpaOnnxGetKeywordResult(kws, st);
      if (r && r->keyword && r->keyword[0]) {
        printf("wake\t%s\t%.2f\n", r->keyword, secs);
        fflush(stdout);
        SherpaOnnxResetKeywordStream(kws, st);
      }
      if (r)
        SherpaOnnxDestroyKeywordResult(r);
    }
  }
  printf("done\t%.1f\t%.2f\n", secs, (double)clock() / CLOCKS_PER_SEC);
  fflush(stdout);
  SherpaOnnxDestroyOnlineStream(st);
  SherpaOnnxDestroyKeywordSpotter(kws);
  return 0;
}
