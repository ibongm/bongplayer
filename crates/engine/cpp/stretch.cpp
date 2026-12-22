// Small C interface over the vendored Signalsmith Stretch library (MIT).
// All buffers are interleaved stereo floats.
#include <signalsmith-stretch.h>
#include <new>

struct View {
    float *p;
    struct Chan {
        float *p;
        float &operator[](int i) const { return p[i * 2]; }
    };
    Chan operator[](int c) const { return Chan{p + c}; }
};

using Engine = signalsmith::stretch::SignalsmithStretch<float>;

extern "C" {
void *bp_stretch_new(float rate) {
    Engine *e = new (std::nothrow) Engine();
    // Split computation spreads the FFT work evenly over sound-card callbacks.
    if (e) e->presetDefault(2, rate, true);
    return e;
}
void bp_stretch_free(void *e) { delete static_cast<Engine *>(e); }
int bp_stretch_in_latency(void *e) { return static_cast<Engine *>(e)->inputLatency(); }
int bp_stretch_out_latency(void *e) { return static_cast<Engine *>(e)->outputLatency(); }
int bp_stretch_history(void *e) {
    Engine *s = static_cast<Engine *>(e);
    return s->blockSamples() + s->intervalSamples();
}
void bp_stretch_reset(void *e) { static_cast<Engine *>(e)->reset(); }
void bp_stretch_seek(void *e, float *in, int n, double rate) {
    static_cast<Engine *>(e)->seek(View{in}, n, rate);
}
void bp_stretch_process(void *e, float *in, int n_in, float *out, int n_out) {
    static_cast<Engine *>(e)->process(View{in}, n_in, View{out}, n_out);
}
}
