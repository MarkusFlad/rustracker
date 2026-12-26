/* A stand-in for libasound.so.2 for the tests of the Linux edition (linux/test.sh): the
 * functions rustracker uses, with a "device" that plays 44100 frames per second in real
 * time from a buffer as large as the latency asked for, and writes everything it gets into
 * the WAV file $FAKE_ALSA_WAV. Like ALSA after snd_pcm_set_params it starts once the buffer
 * is full; when it runs dry, that counts as an underrun and the next call reports -EPIPE, as
 * the real library does.
 *   cc -shared -fPIC -O2 -o libasound.so.2 fake_asound.c
 */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

typedef struct {
    FILE *wav;
    unsigned rate, channels;
    long buffer;        /* frames */
    long written;       /* frames */
    double t0;          /* when the device started playing (s), < 0 before */
    int xrun;           /* an underrun not yet reported */
    long underruns;
} pcm_t;

static double now_s(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec * 1e-9;
}

/* frames the device has played so far; notes an underrun when it ran out */
static long played(pcm_t *p) {
    if (p->t0 < 0) return 0;
    long n = (long)((now_s() - p->t0) * p->rate);
    if (n > p->written) { /* ran dry: start again from what is there */
        p->underruns++;
        p->xrun = 1;
        p->t0 = -1;
        return p->written;
    }
    return n;
}

static void header(pcm_t *p, uint32_t frames) {
    uint32_t bytes = frames * p->channels * 2, rate = p->rate, br = rate * p->channels * 2;
    uint16_t ch = (uint16_t)p->channels, align = (uint16_t)(p->channels * 2), bits = 16, fmt = 1;
    uint32_t riff = 36 + bytes, sixteen = 16;
    fseek(p->wav, 0, SEEK_SET);
    fwrite("RIFF", 1, 4, p->wav); fwrite(&riff, 4, 1, p->wav); fwrite("WAVEfmt ", 1, 8, p->wav);
    fwrite(&sixteen, 4, 1, p->wav); fwrite(&fmt, 2, 1, p->wav); fwrite(&ch, 2, 1, p->wav);
    fwrite(&rate, 4, 1, p->wav); fwrite(&br, 4, 1, p->wav); fwrite(&align, 2, 1, p->wav);
    fwrite(&bits, 2, 1, p->wav); fwrite("data", 1, 4, p->wav); fwrite(&bytes, 4, 1, p->wav);
    fseek(p->wav, 0, SEEK_END);
}

int snd_pcm_open(pcm_t **pcm, const char *name, int stream, int mode) {
    (void)mode;
    if (stream != 0 || strcmp(name, "default")) return -ENOENT;
    pcm_t *p = calloc(1, sizeof *p);
    const char *path = getenv("FAKE_ALSA_WAV");
    p->wav = fopen(path ? path : "/dev/null", "wb");
    p->t0 = -1;
    *pcm = p;
    return 0;
}

int snd_pcm_set_params(pcm_t *p, int format, int access, unsigned channels, unsigned rate,
                       int resample, unsigned latency_us) {
    (void)resample;
    if (format != 2 || access != 3) return -EINVAL; /* S16_LE, RW_INTERLEAVED */
    p->channels = channels;
    p->rate = rate;
    p->buffer = (long)((double)latency_us * rate / 1e6);
    header(p, 0);
    return 0;
}

long snd_pcm_avail_update(pcm_t *p) {
    long room = p->buffer - (p->written - played(p));
    if (p->xrun) return -EPIPE;
    return room < 0 ? 0 : room;
}

long snd_pcm_writei(pcm_t *p, const void *buf, unsigned long frames) {
    if (p->xrun) return -EPIPE;
    long room = p->buffer - (p->written - played(p));
    if (room <= 0) return -EAGAIN;
    if ((long)frames > room) frames = (unsigned long)room;
    fwrite(buf, (size_t)p->channels * 2, frames, p->wav);
    p->written += (long)frames;
    if (p->t0 < 0 && p->written - played(p) >= p->buffer) /* starts when full, as ALSA does */
        p->t0 = now_s() - (double)played(p) / p->rate;
    return (long)frames;
}

int snd_pcm_delay(pcm_t *p, long *delay) {
    *delay = p->written - played(p);
    return 0;
}

int snd_pcm_recover(pcm_t *p, int err, int silent) {
    (void)silent;
    if (err != -EPIPE) return err;
    p->xrun = 0;
    return 0;
}

int snd_pcm_drain(pcm_t *p) { (void)p; return 0; }

int snd_pcm_close(pcm_t *p) {
    header(p, (uint32_t)p->written);
    fclose(p->wav);
    fprintf(stderr, "[fake alsa] %ld frames, %ld underruns\n", p->written, p->underruns);
    free(p);
    return 0;
}

const char *snd_strerror(int e) { return strerror(e < 0 ? -e : e); }
