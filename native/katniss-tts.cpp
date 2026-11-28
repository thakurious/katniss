// katniss-tts: a warm Qwen3-TTS voice for Almanac's spike (A17.11). Built inside predict-woo/qwen3-tts.cpp (MIT, commit
// 134251f) with native/qwen3-tts.patch applied (synthesize_with_embedding gains a streaming callback; this target is
// added to its CMakeLists): cmake -S ggml -B ggml/build -DGGML_VULKAN=ON && cmake --build ggml/build -j8 &&
// cmake -S . -B build && cmake --build build -j8 --target katniss-tts. Models: TeALO/qwen3-tts-gguf (Apache-2.0)
// qwen3-tts-0.6b-q8_0.gguf + qwen3-tts-tokenizer-f16.gguf in one folder (the loader finds the model by its prefix).
// Set QWEN3_TTS_STREAM_CHUNK_FRAMES=12 (1 s first chunk at 12 Hz) and QWEN3_TTS_STREAM_CONTEXT_FRAMES=12 (the
// library's floor; the default 48 re-decodes 5 x the audio and makes streaming slower than real time here). Loads the models once, makes the speaker
// embedding from one reference clip once, then for each stdin line streams speech and reports timing on stderr:
//   READY <ms>            after loading
//   FIRST <ms>            when the first audio chunk of a line is ready (from reading the line)
//   DONE <ms> <audio_s>   when the line is finished; the line's audio is written to <out_prefix><n>.wav
// With <out_prefix> "-", the audio goes to stdout instead, as it is made: chunks of 24 kHz mono f32le, each after its
// length in bytes (u32 LE), and a zero length at the end of every line (almanacd pipes them into pw-play). SIGUSR1 stops
// the line being spoken (the next chunk is its last), so "stop" doesn't wait for the whole line to be generated.
// Usage: katniss-tts <model_dir> <reference.wav> <out_prefix|-> [threads] [temperature]
#include "qwen3_tts.h"
#include <algorithm>
#include <atomic>
#include <chrono>
#include <csignal>
#include <cstdio>
#include <iostream>
#include <string>
#include <vector>

using clk = std::chrono::steady_clock;
static long ms_since(clk::time_point t) {
    return (long)std::chrono::duration_cast<std::chrono::milliseconds>(clk::now() - t).count();
}

static std::atomic<bool> g_stop{false};
static void on_usr1(int) { g_stop = true; }

static void put_u32(uint32_t v) { fwrite(&v, 4, 1, stdout); }

int main(int argc, char ** argv) {
    std::signal(SIGUSR1, on_usr1);
    if (argc < 4) {
        fprintf(stderr, "usage: %s <model_dir> <reference.wav> <out_prefix> [threads] [temperature]\n", argv[0]);
        return 2;
    }
    auto t0 = clk::now();
    qwen3_tts::Qwen3TTS tts;
    if (!tts.load_models(argv[1])) { fprintf(stderr, "ERROR %s\n", tts.get_error().c_str()); return 1; }
    qwen3_tts::tts_params params;
    params.print_timing = false;
    params.n_threads = argc > 4 ? atoi(argv[4]) : 8;
    if (argc > 5) params.temperature = (float)atof(argv[5]);
    std::vector<float> ref;
    int sr = 0;
    if (!qwen3_tts::load_audio_file(argv[2], ref, sr)) { fprintf(stderr, "ERROR can't read %s\n", argv[2]); return 1; }
    std::vector<float> emb;
    if (!tts.extract_speaker_embedding(ref.data(), (int32_t)ref.size(), emb, params)) {
        fprintf(stderr, "ERROR %s\n", tts.get_error().c_str());
        return 1;
    }
    // Warm the graphs once so the first real line pays no first-run cost.
    tts.synthesize_with_embedding("Ready.", emb.data(), (int32_t)emb.size(), params);
    fprintf(stderr, "READY %ld\n", ms_since(t0));
    std::string line;
    int n = 0;
    while (std::getline(std::cin, line)) {
        if (line.empty()) continue;
        if (line == "exit") break;
        const bool pcm = std::string(argv[3]) == "-";
        auto t = clk::now();
        bool first = true;
        g_stop = false;
        auto cb = [&](const float * samples, size_t n) {
            if (first) { fprintf(stderr, "FIRST %ld\n", ms_since(t)); first = false; }
            if (pcm && n > 0) {
                put_u32((uint32_t)(n * sizeof(float)));
                fwrite(samples, sizeof(float), n, stdout);
                fflush(stdout);
            }
            return !g_stop.load();
        };
        // Streaming has no babble guard: a short line can run on for seconds. Cap the audio by the text
        // (12 frames a second; she speaks ~12-15 characters a second), with room for a slow persona.
        params.max_audio_tokens = std::min<int32_t>(4096, (int32_t)(line.size() * 1.8) + 24);
        auto r = tts.synthesize_with_embedding(line, emb.data(), (int32_t)emb.size(), params, cb);
        if (pcm) { put_u32(0); fflush(stdout); }
        if (!r.success && !g_stop) { fprintf(stderr, "ERROR %s\n", r.error_msg.c_str()); continue; }
        if (!pcm) {
            std::string out = std::string(argv[3]) + std::to_string(n++) + ".wav";
            qwen3_tts::save_audio_file(out, r.audio, r.sample_rate);
        }
        fprintf(stderr, "DONE %ld %.2f\n", ms_since(t), (double)r.audio.size() / r.sample_rate);
    }
    return 0;
}
