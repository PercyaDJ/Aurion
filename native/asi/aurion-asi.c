/*
 * aurion-asi: one photo from a ZWO ASI USB camera.
 *
 *   aurion-asi list
 *   aurion-asi capture --exposure-us N --gain G --out FILE
 *                      [--roi x,y,w,h] [--bias]
 *
 * A separate program on purpose: the ZWO library only exists for glibc (the
 * Aurion binary is static, musl) and is closed source. A crash or a hang in
 * it kills this process, never the night.
 *
 * The library is loaded at run time (dlopen), next to this program, or from
 * $AURION_ASI_LIB (tests). One JSON object per line on stdout; errors on
 * stderr, always starting with "asi: " (core::camera_info reads them).
 * --gain is in the unit of the camera, 0.1 dB. --roi is in fractions of the
 * sensor. --bias takes one more frame first, at the shortest exposure, and
 * reports its mean: the black level.
 */
#define _DEFAULT_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <libgen.h>
#include <limits.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <time.h>
#include <unistd.h>

#include "ASICamera2.h"

static struct {
	int (*count)(void);
	ASI_ERROR_CODE (*property)(ASI_CAMERA_INFO *, int);
	ASI_ERROR_CODE (*open)(int);
	ASI_ERROR_CODE (*init)(int);
	ASI_ERROR_CODE (*close)(int);
	ASI_ERROR_CODE (*num_controls)(int, int *);
	ASI_ERROR_CODE (*control_caps)(int, int, ASI_CONTROL_CAPS *);
	ASI_ERROR_CODE (*get)(int, ASI_CONTROL_TYPE, long *, ASI_BOOL *);
	ASI_ERROR_CODE (*set)(int, ASI_CONTROL_TYPE, long, ASI_BOOL);
	ASI_ERROR_CODE (*format)(int, int, int, int, ASI_IMG_TYPE);
	ASI_ERROR_CODE (*start_pos)(int, int, int);
	ASI_ERROR_CODE (*start)(int, ASI_BOOL);
	ASI_ERROR_CODE (*stop)(int);
	ASI_ERROR_CODE (*status)(int, ASI_EXPOSURE_STATUS *);
	ASI_ERROR_CODE (*data)(int, unsigned char *, long);
} asi;

static volatile sig_atomic_t stopped;
static int opened = -1;

static void on_signal(int s)
{
	(void)s;
	stopped = 1;
	/* A call stuck in the library must not outlive the request */
	alarm(3);
}

static void fail(const char *what, int code)
{
	fprintf(stderr, "asi: %s (code %d)\n", what, code);
	if (opened >= 0)
		asi.close(opened);
	exit(1);
}

static void *symbol(void *lib, const char *name)
{
	void *p = dlsym(lib, name);
	if (!p) {
		fprintf(stderr, "asi: library unusable: %s missing\n", name);
		exit(1);
	}
	return p;
}

static void load(void)
{
	char path[PATH_MAX], exe[PATH_MAX];
	const char *env = getenv("AURION_ASI_LIB");
	if (env) {
		snprintf(path, sizeof path, "%s", env);
	} else {
		ssize_t n = readlink("/proc/self/exe", exe, sizeof exe - 1);
		if (n < 0)
			n = 0;
		exe[n] = 0;
		if ((size_t)snprintf(path, sizeof path, "%s/libASICamera2.so", dirname(exe)) >= sizeof path)
			fail("library path too long", 0);
	}
	void *lib = dlopen(path, RTLD_NOW);
	if (!lib) {
		fprintf(stderr, "asi: library unusable: %s\n", dlerror());
		exit(1);
	}
	/* POSIX dlsym idiom: a data pointer stored in a function pointer */
#define LOAD(field, name) *(void **)&asi.field = symbol(lib, name)
	LOAD(count, "ASIGetNumOfConnectedCameras");
	LOAD(property, "ASIGetCameraProperty");
	LOAD(open, "ASIOpenCamera");
	LOAD(init, "ASIInitCamera");
	LOAD(close, "ASICloseCamera");
	LOAD(num_controls, "ASIGetNumOfControls");
	LOAD(control_caps, "ASIGetControlCaps");
	LOAD(get, "ASIGetControlValue");
	LOAD(set, "ASISetControlValue");
	LOAD(format, "ASISetROIFormat");
	LOAD(start_pos, "ASISetStartPos");
	LOAD(start, "ASIStartExposure");
	LOAD(stop, "ASIStopExposure");
	LOAD(status, "ASIGetExpStatus");
	LOAD(data, "ASIGetDataAfterExp");
}

/* Name of the camera, safe inside a JSON string */
static const char *name_of(const ASI_CAMERA_INFO *c)
{
	static char out[65];
	size_t n = 0;
	for (; n < 64 && c->Name[n]; n++) {
		char ch = c->Name[n];
		out[n] = (ch < ' ' || ch > '~' || ch == '"' || ch == '\\') ? '_' : ch;
	}
	out[n] = 0;
	return out;
}

static void print_info(const ASI_CAMERA_INFO *c)
{
	printf("\"name\":\"%s\",\"sensor_width\":%ld,\"sensor_height\":%ld,\"color\":%s,\"bayer\":%d,"
	       "\"pixel_um\":%.3f,\"bits\":%d,\"usb3\":%s",
	       name_of(c), c->MaxWidth, c->MaxHeight, c->IsColorCam ? "true" : "false", (int)c->BayerPattern,
	       c->PixelSize, c->BitDepth, c->IsUSB3Host ? "true" : "false");
}

static int cmd_list(void)
{
	int n = asi.count();
	for (int i = 0; i < n; i++) {
		ASI_CAMERA_INFO c;
		memset(&c, 0, sizeof c);
		if (asi.property(&c, i) != ASI_SUCCESS)
			continue;
		printf("{");
		print_info(&c);
		printf("}\n");
	}
	return 0;
}

static long clamp(long v, long lo, long hi)
{
	return v < lo ? lo : v > hi ? hi : v;
}

/* Caps of a control; 0 when this camera does not have it */
static int caps_of(int id, ASI_CONTROL_TYPE type, ASI_CONTROL_CAPS *out)
{
	int n = 0;
	if (asi.num_controls(id, &n) != ASI_SUCCESS)
		return 0;
	for (int i = 0; i < n; i++)
		if (asi.control_caps(id, i, out) == ASI_SUCCESS && (int)out->ControlType == (int)type)
			return 1;
	return 0;
}

static void set_if_present(int id, ASI_CONTROL_TYPE type, long value)
{
	ASI_CONTROL_CAPS c;
	if (caps_of(id, type, &c) && c.IsWritable)
		asi.set(id, type, clamp(value, c.MinValue, c.MaxValue), ASI_FALSE);
}

static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

/* One exposure into buf. A frame lost on the USB bus is tried once more. */
static void expose(int id, long us, unsigned char *buf, long size)
{
	for (int attempt = 0;; attempt++) {
		int e = asi.set(id, ASI_EXPOSURE, us, ASI_FALSE);
		if (e != ASI_SUCCESS)
			fail("exposure time refused", e);
		if ((e = asi.start(id, ASI_FALSE)) != ASI_SUCCESS)
			fail("exposure not started", e);
		double end = now() + (double)us / 1e6;
		ASI_EXPOSURE_STATUS st = ASI_EXP_WORKING;
		for (;;) {
			/* Sleep until the end of the exposure, then look often */
			double left = end - now();
			usleep(left > 0.25 ? 200000 : left > 0.02 ? 10000 : 2000);
			if (stopped) {
				asi.stop(id);
				fail("interrupted", 0);
			}
			if ((e = asi.status(id, &st)) != ASI_SUCCESS)
				fail("camera lost", e);
			if (st != ASI_EXP_WORKING)
				break;
			if (now() > end + 15) {
				asi.stop(id);
				fail("exposure timeout", 0);
			}
		}
		if (st == ASI_EXP_SUCCESS) {
			if ((e = asi.data(id, buf, size)) == ASI_SUCCESS)
				return;
		}
		if (attempt == 1)
			fail("exposure failed", (int)st);
	}
}

static double mean_of(const unsigned char *buf, long size)
{
	const uint16_t *p = (const uint16_t *)(const void *)buf;
	uint64_t sum = 0;
	long n = size / 2;
	for (long i = 0; i < n; i++)
		sum += p[i];
	return n ? (double)sum / (double)n : 0;
}

static long number(const char *text)
{
	char *end;
	errno = 0;
	long v = strtol(text, &end, 10);
	if (errno || end == text || *end || v < 0)
		fail("bad number", 0);
	return v;
}

static int cmd_capture(int argc, char **argv)
{
	long exposure = 0, gain = 0;
	const char *out = NULL;
	double rx = 0, ry = 0, rw = 1, rh = 1;
	int bias = 0;
	for (int i = 2; i < argc; i++) {
		const char *a = argv[i];
		if (!strcmp(a, "--bias")) {
			bias = 1;
			continue;
		}
		if (i + 1 >= argc)
			fail("missing value", 0);
		const char *v = argv[++i];
		if (!strcmp(a, "--exposure-us"))
			exposure = number(v);
		else if (!strcmp(a, "--gain"))
			gain = number(v);
		else if (!strcmp(a, "--out"))
			out = v;
		else if (!strcmp(a, "--roi")) {
			if (sscanf(v, "%lf,%lf,%lf,%lf", &rx, &ry, &rw, &rh) != 4 || !(rx >= 0 && ry >= 0 && rw > 0 && rh > 0) ||
			    rx + rw > 1.0001 || ry + rh > 1.0001)
				fail("bad roi", 0);
		} else
			fail("unknown option", 0);
	}
	if (!out || exposure <= 0)
		fail("--out and --exposure-us are required", 0);

	if (asi.count() < 1)
		fail("no camera", 0);
	ASI_CAMERA_INFO info;
	memset(&info, 0, sizeof info);
	int e = asi.property(&info, 0);
	if (e != ASI_SUCCESS)
		fail("camera lost", e);
	int id = info.CameraID;
	if ((e = asi.open(id)) != ASI_SUCCESS)
		fail("camera not opened", e);
	opened = id;
	if ((e = asi.init(id)) != ASI_SUCCESS)
		fail("camera not initialised", e);
	asi.stop(id); /* exposure left by a killed process */

	/* The library wants a width multiple of 8 and an even height; an even
	 * origin keeps the Bayer pattern */
	long w = clamp((long)(rw * (double)info.MaxWidth + 0.5), 64, info.MaxWidth) / 8 * 8;
	long h = clamp((long)(rh * (double)info.MaxHeight + 0.5), 64, info.MaxHeight) / 2 * 2;
	long x = clamp((long)(rx * (double)info.MaxWidth), 0, info.MaxWidth - w) / 2 * 2;
	long y = clamp((long)(ry * (double)info.MaxHeight), 0, info.MaxHeight - h) / 2 * 2;
	if ((e = asi.format(id, (int)w, (int)h, 1, ASI_IMG_RAW16)) != ASI_SUCCESS)
		fail("image format refused", e);
	if ((e = asi.start_pos(id, (int)x, (int)y)) != ASI_SUCCESS)
		fail("image position refused", e);

	ASI_CONTROL_CAPS c;
	long min_us = 32;
	if (caps_of(id, ASI_EXPOSURE, &c)) {
		min_us = c.MinValue;
		exposure = clamp(exposure, c.MinValue, c.MaxValue);
	}
	if (caps_of(id, ASI_GAIN, &c))
		gain = clamp(gain, c.MinValue, c.MaxValue);
	if ((e = asi.set(id, ASI_GAIN, gain, ASI_FALSE)) != ASI_SUCCESS)
		fail("gain refused", e);
	/* Full ADC resolution, and a calm USB bus: thin cables and shared ports
	 * lose frames at full speed */
	set_if_present(id, ASI_HIGH_SPEED_MODE, 0);
	set_if_present(id, ASI_BANDWIDTHOVERLOAD, 40);

	/* A hang inside the library: SIGALRM kills the process */
	alarm((unsigned)(exposure / 1000000 * 2 + 45));

	long size = w * h * 2;
	unsigned char *buf = malloc((size_t)size);
	if (!buf)
		fail("out of memory", 0);
	double bias_mean = -1;
	if (bias) {
		expose(id, min_us, buf, size);
		bias_mean = mean_of(buf, size);
	}
	expose(id, exposure, buf, size);

	long offset = -1, temp = LONG_MIN, got_gain = gain, got_us = exposure;
	ASI_BOOL is_auto;
	asi.get(id, ASI_OFFSET, &offset, &is_auto);
	if (asi.get(id, ASI_TEMPERATURE, &temp, &is_auto) != ASI_SUCCESS)
		temp = LONG_MIN;
	asi.get(id, ASI_GAIN, &got_gain, &is_auto);
	asi.get(id, ASI_EXPOSURE, &got_us, &is_auto);
	asi.close(id);
	opened = -1;

	FILE *f = fopen(out, "wb");
	if (!f || fwrite(buf, 1, (size_t)size, f) != (size_t)size || fclose(f) != 0)
		fail("image not written", errno);
	printf("{");
	print_info(&info);
	printf(",\"width\":%ld,\"height\":%ld,\"exposure_us\":%ld,\"gain\":%ld,\"offset\":%ld,\"mean\":%.3f", w, h, got_us,
	       got_gain, offset, mean_of(buf, size));
	if (temp != LONG_MIN)
		printf(",\"temp_c\":%.1f", (double)temp / 10);
	if (bias)
		printf(",\"bias_us\":%ld,\"bias_mean\":%.3f", min_us, bias_mean);
	printf("}\n");
	free(buf);
	return 0;
}

int main(int argc, char **argv)
{
	struct sigaction sa;
	memset(&sa, 0, sizeof sa);
	sa.sa_handler = on_signal;
	sigaction(SIGTERM, &sa, NULL);
	sigaction(SIGINT, &sa, NULL);
	/* Aurion gave up on this photo: free the camera too */
	prctl(PR_SET_PDEATHSIG, SIGTERM);
	if (argc < 2) {
		fprintf(stderr, "asi: usage: aurion-asi list | capture ...\n");
		return 2;
	}
	load();
	if (!strcmp(argv[1], "list"))
		return cmd_list();
	if (!strcmp(argv[1], "capture"))
		return cmd_capture(argc, argv);
	fprintf(stderr, "asi: unknown command\n");
	return 2;
}
