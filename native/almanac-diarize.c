/* almanac-diarize: who spoke when in one WAV (16 kHz mono s16), and a voice embedding for each speaker.
 *
 *   almanac-diarize WAV SEGMENTATION.onnx EMBEDDING.onnx [THREADS] [THRESHOLD] [NUM_SPEAKERS]
 *
 * Prints one JSON object on stdout:
 *   {"seconds": 123.4, "segments": [{"start": 0.5, "end": 4.2, "speaker": 0}, ...],
 *    "speakers": [{"id": 0, "seconds": 61.0, "embedding": [0.01, ...]}, ...]}
 *
 * It is a process of its own, so its memory goes back when it exits (PLAN A6.5, D4). Built against the
 * sherpa-onnx C API (k2-fsa/sherpa-onnx, Apache 2.0); see docs/DECISIONS.md D21 and native/build.sh.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "sherpa-onnx/c-api/c-api.h"

#define MAX_EMBED_SECONDS 90

int main(int argc, char **argv) {
  if (argc < 4) {
    fprintf(stderr, "usage: %s WAV SEGMENTATION.onnx EMBEDDING.onnx [THREADS] [THRESHOLD] [NUM_SPEAKERS]\n", argv[0]);
    return 2;
  }
  int threads = argc > 4 ? atoi(argv[4]) : 4;
  float threshold = argc > 5 ? (float)atof(argv[5]) : 0.5f;
  int num_speakers = argc > 6 ? atoi(argv[6]) : 0;

  const SherpaOnnxWave *wave = SherpaOnnxReadWave(argv[1]);
  if (!wave) {
    fprintf(stderr, "can't read %s (needs 16-bit PCM mono)\n", argv[1]);
    return 3;
  }

  SherpaOnnxOfflineSpeakerDiarizationConfig cfg;
  memset(&cfg, 0, sizeof(cfg));
  cfg.segmentation.pyannote.model = argv[2];
  cfg.segmentation.num_threads = threads;
  cfg.segmentation.provider = "cpu";
  cfg.embedding.model = argv[3];
  cfg.embedding.num_threads = threads;
  cfg.embedding.provider = "cpu";
  cfg.clustering.num_clusters = num_speakers;
  cfg.clustering.threshold = threshold;
  cfg.min_duration_on = 0.3f;
  cfg.min_duration_off = 0.5f;

  const SherpaOnnxOfflineSpeakerDiarization *sd = SherpaOnnxCreateOfflineSpeakerDiarization(&cfg);
  if (!sd) {
    fprintf(stderr, "can't load the models\n");
    SherpaOnnxFreeWave(wave);
    return 4;
  }
  if (SherpaOnnxOfflineSpeakerDiarizationGetSampleRate(sd) != wave->sample_rate) {
    fprintf(stderr, "sample rate %d, the model wants %d\n", wave->sample_rate,
            SherpaOnnxOfflineSpeakerDiarizationGetSampleRate(sd));
    return 5;
  }

  const SherpaOnnxOfflineSpeakerDiarizationResult *r =
      SherpaOnnxOfflineSpeakerDiarizationProcess(sd, wave->samples, wave->num_samples);
  if (!r) {
    fprintf(stderr, "diarization failed\n");
    return 6;
  }
  int n = SherpaOnnxOfflineSpeakerDiarizationResultGetNumSegments(r);
  int speakers = SherpaOnnxOfflineSpeakerDiarizationResultGetNumSpeakers(r);
  const SherpaOnnxOfflineSpeakerDiarizationSegment *seg =
      SherpaOnnxOfflineSpeakerDiarizationResultSortByStartTime(r);

  printf("{\"seconds\":%.2f,\"segments\":[", (double)wave->num_samples / wave->sample_rate);
  for (int i = 0; i < n; i++)
    printf("%s{\"start\":%.2f,\"end\":%.2f,\"speaker\":%d}", i ? "," : "", seg[i].start, seg[i].end, seg[i].speaker);
  printf("],\"speakers\":[");

  SherpaOnnxSpeakerEmbeddingExtractorConfig ecfg;
  memset(&ecfg, 0, sizeof(ecfg));
  ecfg.model = argv[3];
  ecfg.num_threads = threads;
  ecfg.provider = "cpu";
  const SherpaOnnxSpeakerEmbeddingExtractor *ex = SherpaOnnxCreateSpeakerEmbeddingExtractor(&ecfg);
  int dim = ex ? SherpaOnnxSpeakerEmbeddingExtractorDim(ex) : 0;

  float *buf = malloc(sizeof(float) * (size_t)wave->sample_rate * MAX_EMBED_SECONDS);
  int first = 1;
  for (int s = 0; s < speakers; s++) {
    size_t have = 0;
    double secs = 0;
    for (int i = 0; i < n; i++) {
      if (seg[i].speaker != s) continue;
      secs += seg[i].end - seg[i].start;
      long from = (long)(seg[i].start * wave->sample_rate);
      long to = (long)(seg[i].end * wave->sample_rate);
      if (from < 0) from = 0;
      if (to > wave->num_samples) to = wave->num_samples;
      for (long k = from; k < to && have < (size_t)wave->sample_rate * MAX_EMBED_SECONDS; k++)
        buf[have++] = wave->samples[k];
    }
    if (have == 0) continue;
    printf("%s{\"id\":%d,\"seconds\":%.2f,\"embedding\":[", first ? "" : ",", s, secs);
    first = 0;
    if (ex && have > (size_t)wave->sample_rate) { /* at least a second of this voice */
      const SherpaOnnxOnlineStream *st = SherpaOnnxSpeakerEmbeddingExtractorCreateStream(ex);
      SherpaOnnxOnlineStreamAcceptWaveform(st, wave->sample_rate, buf, (int32_t)have);
      SherpaOnnxOnlineStreamInputFinished(st);
      if (SherpaOnnxSpeakerEmbeddingExtractorIsReady(ex, st)) {
        const float *e = SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding(ex, st);
        for (int d = 0; d < dim; d++) printf("%s%.6f", d ? "," : "", e[d]);
        SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding(e);
      }
      SherpaOnnxDestroyOnlineStream(st);
    }
    printf("]}");
  }
  printf("]}\n");

  free(buf);
  if (ex) SherpaOnnxDestroySpeakerEmbeddingExtractor(ex);
  SherpaOnnxOfflineSpeakerDiarizationDestroySegment(seg);
  SherpaOnnxOfflineSpeakerDiarizationDestroyResult(r);
  SherpaOnnxDestroyOfflineSpeakerDiarization(sd);
  SherpaOnnxFreeWave(wave);
  return 0;
}
