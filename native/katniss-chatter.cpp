// katniss-chatter: a warm Chatterbox Turbo voice for Katniss (Resemble AI, MIT; through gianni-cor/chatterbox.cpp, MIT,
// GGML with Vulkan on the Arc GPU). The same line protocol as katniss-tts (native/katniss-tts.cpp), so katnissd's
// voice_warm drives it unchanged:
//   READY <ms> 24000         on stderr after loading (the models, and the persona's voice from its reference clip)
//   FIRST <ms>               when a line's first audio chunk is ready
//   DONE <ms> <audio_s>      when the line is finished
// With <out> "-", audio goes to stdout as it is made: chunks of 24 kHz mono f32le, each after its length in bytes
// (u32 LE), and a zero length after every line; else each line is written to <out><n>.wav. SIGUSR1 stops the line.
// Chatterbox reads her non-verbal and style tags in the text itself ("[sigh]", "[chuckle]", "[happy]"): the daemon
// decides which may be spoken. A line "@<take>\t<text>" is spoken as <text> (the take is the daemon's business).
//
//   katniss-chatter <models_dir> <reference.wav> <out|-> [threads] [seed]
//
// <models_dir> holds chatterbox-t3-turbo*.gguf and chatterbox-s3gen*.gguf (the first of each, so a quantised pair
// can replace the f16 one). Built inside chatterbox.cpp (native/chatterbox-tts.sh).
#include "tts-cpp/chatterbox/engine.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <csignal>
#include <cstdio>
#include <cstring>
#include <dirent.h>
#include <iostream>
#include <string>
#include <vector>

using clk = std::chrono::steady_clock;
static long ms_since(clk::time_point t) {
    return (long)std::chrono::duration_cast<std::chrono::milliseconds>(clk::now() - t).count();
}

static tts_cpp::chatterbox::Engine * g_engine = nullptr;
static std::atomic<bool> g_stop{false};
static void on_usr1(int) {
    g_stop = true;
    if (g_engine) g_engine->cancel();
}

static void put_u32(uint32_t v) { fwrite(&v, 4, 1, stdout); }

static std::string first_with_prefix(const std::string & dir, const std::string & prefix) {
    std::vector<std::string> names;
    if (DIR * d = opendir(dir.c_str())) {
        while (dirent * e = readdir(d)) {
            std::string n = e->d_name;
            if (n.rfind(prefix, 0) == 0 && n.size() > 5 && n.substr(n.size() - 5) == ".gguf") names.push_back(n);
        }
        closedir(d);
    }
    if (names.empty()) return "";
    std::sort(names.begin(), names.end());
    return dir + "/" + names.front();
}

static void write_wav(const std::string & path, const std::vector<float> & pcm) {
    FILE * f = fopen(path.c_str(), "wb");
    if (!f) return;
    uint32_t bytes = (uint32_t)(pcm.size() * 4), rate = 24000, brate = rate * 4, riff = 36 + bytes, fmt = 16;
    uint16_t ftype = 3, ch = 1, align = 4, bits = 32;
    fwrite("RIFF", 1, 4, f); fwrite(&riff, 4, 1, f); fwrite("WAVEfmt ", 1, 8, f); fwrite(&fmt, 4, 1, f);
    fwrite(&ftype, 2, 1, f); fwrite(&ch, 2, 1, f); fwrite(&rate, 4, 1, f); fwrite(&brate, 4, 1, f);
    fwrite(&align, 2, 1, f); fwrite(&bits, 2, 1, f); fwrite("data", 1, 4, f); fwrite(&bytes, 4, 1, f);
    fwrite(pcm.data(), 4, pcm.size(), f);
    fclose(f);
}

int main(int argc, char ** argv) {
    std::signal(SIGUSR1, on_usr1);
    if (argc < 4) {
        fprintf(stderr, "usage: %s <models_dir> <reference.wav> <out|-> [threads] [seed]\n", argv[0]);
        return 2;
    }
    auto t0 = clk::now();
    const std::string models = argv[1];
    tts_cpp::chatterbox::EngineOptions o;
    o.t3_gguf_path = first_with_prefix(models, "chatterbox-t3-turbo");
    o.s3gen_gguf_path = first_with_prefix(models, "chatterbox-s3gen");
    if (o.t3_gguf_path.empty() || o.s3gen_gguf_path.empty()) {
        fprintf(stderr, "ERROR no chatterbox-t3-turbo*.gguf / chatterbox-s3gen*.gguf in %s\n", models.c_str());
        return 1;
    }
    o.reference_audio = argv[2];
    o.n_gpu_layers = 99;
    o.n_threads = argc > 4 ? atoi(argv[4]) : 4;
    o.seed = argc > 5 ? atoi(argv[5]) : 42;
    // About a second of speech per chunk, the first one smaller so the first audio comes early.
    o.stream_chunk_tokens = getenv("KATNISS_CHATTER_CHUNK") ? atoi(getenv("KATNISS_CHATTER_CHUNK")) : 25;
    o.stream_first_chunk_tokens = getenv("KATNISS_CHATTER_FIRST") ? atoi(getenv("KATNISS_CHATTER_FIRST")) : 12;
    o.stream_cfm_steps = getenv("KATNISS_CHATTER_CFM") ? atoi(getenv("KATNISS_CHATTER_CFM")) : 2;
    try {
        tts_cpp::chatterbox::Engine engine(o);
        g_engine = &engine;
        // Warm the graphs once, so the first real line pays no first-run cost.
        engine.synthesize("Ready.");
        fprintf(stderr, "READY %ld 24000\n", ms_since(t0));
        const bool pcm = std::string(argv[3]) == "-";
        std::string line;
        int n = 0;
        while (std::getline(std::cin, line)) {
            if (line.empty()) continue;
            if (line == "exit") break;
            if (line[0] == '@') {
                size_t tab = line.find('\t');
                if (tab != std::string::npos) line = line.substr(tab + 1);
            }
            auto t = clk::now();
            bool first = true;
            g_stop = false;
            std::vector<float> all;
            std::size_t made = 0;
            auto cb = [&](const float * s, std::size_t k, int, bool) {
                made += k;
                if (first && k > 0) {
                    fprintf(stderr, "FIRST %ld\n", ms_since(t));
                    first = false;
                }
                if (g_stop) return;
                if (pcm && k > 0) {
                    put_u32((uint32_t)(k * 4));
                    fwrite(s, 4, k, stdout);
                    fflush(stdout);
                } else if (!pcm) {
                    all.insert(all.end(), s, s + k);
                }
            };
            double audio = 0;
            try {
                engine.synthesize(line, cb);
            } catch (const std::exception & e) {
                if (!g_stop) fprintf(stderr, "ERROR %s\n", e.what());
            }
            if (pcm) {
                put_u32(0);
                fflush(stdout);
            } else {
                write_wav(std::string(argv[3]) + std::to_string(n++) + ".wav", all);
            }
            audio = (double)made / 24000.0;
            fprintf(stderr, "DONE %ld %.2f\n", ms_since(t), audio);
        }
        g_engine = nullptr;
    } catch (const std::exception & e) {
        fprintf(stderr, "ERROR %s\n", e.what());
        return 1;
    }
    return 0;
}
