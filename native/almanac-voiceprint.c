/* almanac-voiceprint: a voice embedding for each stretch of speech asked for (PLAN A17.11, D44; spike S3).
 *
 *   almanac-voiceprint EMBEDDING.onnx [THREADS] < lines of "WAV START END" (seconds; WAV is 16 kHz mono s16)
 *   almanac-voiceprint --vad SILERO_VAD.onnx < lines of "WAV"   (speech stretches: {"wav": ..., "segments": [[s, e], ...]})
 *
 * Prints one JSON line per input line: {"wav": "...", "start": 1.0, "end": 3.5, "embedding": [...]} (empty
 * when the stretch is under half a second). The same CAM++ model as almanac-diarize (D21), so voiceprints
 * from either compare. Built against the sherpa-onnx C API; see native/build.sh.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "sherpa-onnx/c-api/c-api.h"

static int vad_mode(const char *model) {
  SherpaOnnxVadModelConfig cfg;
  memset(&cfg, 0, sizeof(cfg));
  cfg.silero_vad.model = model;
  cfg.silero_vad.threshold = 0.5f;
  cfg.silero_vad.min_silence_duration = 0.3f;
  cfg.silero_vad.min_speech_duration = 0.25f;
  cfg.silero_vad.max_speech_duration = 20.0f;
  cfg.silero_vad.window_size = 512;
  cfg.sample_rate = 16000;
  cfg.num_threads = 1;
  cfg.provider = "cpu";
  const SherpaOnnxVoiceActivityDetector *vad = SherpaOnnxCreateVoiceActivityDetector(&cfg, 60.0f);
  if (!vad) {
    fprintf(stderr, "can't load %s\n", model);
    return 1;
  }
  char line[4300], path[4096];
  while (fgets(line, sizeof line, stdin)) {
    if (sscanf(line, "%4095s", path) != 1) continue;
    const SherpaOnnxWave *w = SherpaOnnxReadWave(path);
    printf("{\"wav\":\"%s\",\"segments\":[", path);
    if (w && w->sample_rate == 16000) {
      SherpaOnnxVoiceActivityDetectorReset(vad);
      int first = 1;
      for (int32_t i = 0; i < w->num_samples; i += 512) {
        int32_t n = w->num_samples - i < 512 ? w->num_samples - i : 512;
        SherpaOnnxVoiceActivityDetectorAcceptWaveform(vad, w->samples + i, n);
        if (i + 512 >= w->num_samples) SherpaOnnxVoiceActivityDetectorFlush(vad);
        while (!SherpaOnnxVoiceActivityDetectorEmpty(vad)) {
          const SherpaOnnxSpeechSegment *seg = SherpaOnnxVoiceActivityDetectorFront(vad);
          printf("%s[%.2f,%.2f]", first ? "" : ",", seg->start / 16000.0, (seg->start + seg->n) / 16000.0);
          first = 0;
          SherpaOnnxDestroySpeechSegment(seg);
          SherpaOnnxVoiceActivityDetectorPop(vad);
        }
      }
    }
    printf("]}\n");
    fflush(stdout);
    if (w) SherpaOnnxFreeWave(w);
  }
  SherpaOnnxDestroyVoiceActivityDetector(vad);
  return 0;
}

int main(int argc, char **argv) {
  if (argc > 2 && strcmp(argv[1], "--vad") == 0) return vad_mode(argv[2]);
  if (argc < 2) {
    fprintf(stderr, "usage: %s EMBEDDING.onnx [THREADS] < 'WAV START END' lines\n", argv[0]);
    return 2;
  }
  SherpaOnnxSpeakerEmbeddingExtractorConfig ecfg;
  memset(&ecfg, 0, sizeof(ecfg));
  ecfg.model = argv[1];
  ecfg.num_threads = argc > 2 ? atoi(argv[2]) : 2;
  ecfg.provider = "cpu";
  const SherpaOnnxSpeakerEmbeddingExtractor *ex = SherpaOnnxCreateSpeakerEmbeddingExtractor(&ecfg);
  if (!ex) {
    fprintf(stderr, "can't load %s\n", argv[1]);
    return 1;
  }
  int dim = SherpaOnnxSpeakerEmbeddingExtractorDim(ex);
  char path[4096], last[4096] = "";
  double start, end;
  const SherpaOnnxWave *wave = NULL;
  char line[4300];
  while (fgets(line, sizeof line, stdin)) {
    if (sscanf(line, "%4095s %lf %lf", path, &start, &end) != 3) continue;
    if (strcmp(path, last) != 0) {
      if (wave) SherpaOnnxFreeWave(wave);
      wave = SherpaOnnxReadWave(path);
      strcpy(last, path);
    }
    printf("{\"wav\":\"%s\",\"start\":%.2f,\"end\":%.2f,\"embedding\":[", path, start, end);
    if (wave && wave->sample_rate == 16000) {
      long from = (long)(start * 16000), to = (long)(end * 16000);
      if (from < 0) from = 0;
      if (to > wave->num_samples) to = wave->num_samples;
      if (to - from >= 8000) {
        const SherpaOnnxOnlineStream *st = SherpaOnnxSpeakerEmbeddingExtractorCreateStream(ex);
        SherpaOnnxOnlineStreamAcceptWaveform(st, 16000, wave->samples + from, (int32_t)(to - from));
        SherpaOnnxOnlineStreamInputFinished(st);
        if (SherpaOnnxSpeakerEmbeddingExtractorIsReady(ex, st)) {
          const float *e = SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding(ex, st);
          for (int d = 0; d < dim; d++) printf("%s%.5f", d ? "," : "", e[d]);
          SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding(e);
        }
        SherpaOnnxDestroyOnlineStream(st);
      }
    }
    printf("]}\n");
    fflush(stdout);
  }
  if (wave) SherpaOnnxFreeWave(wave);
  SherpaOnnxDestroySpeakerEmbeddingExtractor(ex);
  return 0;
}
