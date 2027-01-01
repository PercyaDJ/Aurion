/*
 * aurion-asi: one photo from a ZWO ASI USB camera.
 *
 *   aurion-asi list
 *   aurion-asi capture --exposure-us N --gain G --out FILE
 *                      [--roi x,y,w,h] [--bias]
 *   aurion-asi serve
 *   aurion-asi reset BUS DEVICE
 *
 * A separate program on purpose: the ZWO library only exists for glibc (the
 * Aurion binary is static, musl) and is closed source. A crash or a hang in
 * it kills this process, never the night.
 *
 * The library is loaded at run time (dlopen), next to this program, or from
 * $AURION_ASI_LIB (tests). One JSON object per line on stdout; errors on
 * stderr, always starting with "asi: " (core::camera_info reads them).
 * --gain is in the unit of the camera, 0.1 dB. --roi is in fractions of the
 * sensor. --bias takes one more frame after it, at the shortest exposure, and
 * reports its mean: the black level.
 *
 * "serve" keeps the camera open and takes the options of "capture" on stdin,
 * one photo per line, with two more: --next starts the following exposure at
 * once with the same settings, while Aurion works on this photo; --max-age-ms
 * is the age above which such a photo is thrown away. A failure ends the
 * program, like a minute without a request.
 *
 * "reset" is what unplugging and plugging the cable does, for a camera that
 * no longer answers (numbers of `lsusb`).
 */
#define _DEFAULT_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <libgen.h>
#include <limits.h>
#include <poll.h>
#include <linux/usbdevice_fs.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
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
static int serving;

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

static double exposure_end; /* of the exposure in progress */

static void start_exposure(int id, long us)
{
	int e = asi.set(id, ASI_EXPOSURE, us, ASI_FALSE);
	if (e != ASI_SUCCESS)
		fail("exposure time refused", e);
	if ((e = asi.start(id, ASI_FALSE)) != ASI_SUCCESS)
		fail("exposure not started", e);
	exposure_end = now() + (double)us / 1e6;
}

/* Aurion is gone: nobody waits for this photo any more */
static int orphan(void)
{
	struct pollfd p = {.fd = 0, .events = 0};
	return serving && poll(&p, 1, 0) > 0 && (p.revents & (POLLHUP | POLLERR));
}

/* Exposures of this photo lost, then taken again */
static int retaken;

/* End of the exposure in progress, into buf. A frame lost on the USB bus is
 * tried once more. */
static void finish_exposure(int id, long us, unsigned char *buf, long size)
{
	for (int attempt = 0;; attempt++) {
		int e;
		ASI_EXPOSURE_STATUS st = ASI_EXP_WORKING;
		for (;;) {
			if ((e = asi.status(id, &st)) != ASI_SUCCESS)
				fail("camera lost", e);
			if (st != ASI_EXP_WORKING)
				break;
			/* Sleep until the end of the exposure, then look often */
			double left = exposure_end - now();
			usleep(left > 0.25 ? 200000 : left > 0.02 ? 10000 : 2000);
			if (stopped || orphan()) {
				asi.stop(id);
				fail("interrupted", 0);
			}
			if (now() > exposure_end + 15) {
				asi.stop(id);
				fail("exposure timeout", 0);
			}
		}
		if (st == ASI_EXP_SUCCESS && asi.data(id, buf, size) == ASI_SUCCESS)
			return;
		if (attempt == 1)
			fail("exposure failed", (int)st);
		retaken++;
		start_exposure(id, us);
	}
}

static void expose(int id, long us, unsigned char *buf, long size)
{
	start_exposure(id, us);
	finish_exposure(id, us, buf, size);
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

struct request {
	long exposure, gain, max_age_ms;
	const char *out;
	double rx, ry, rw, rh;
	int bias, next;
};

static struct request parse(int argc, char **argv)
{
	struct request q = {.rw = 1, .rh = 1, .max_age_ms = 10000};
	for (int i = 0; i < argc; i++) {
		const char *a = argv[i];
		if (!strcmp(a, "--bias")) {
			q.bias = 1;
			continue;
		}
		if (!strcmp(a, "--next")) {
			q.next = 1;
			continue;
		}
		if (i + 1 >= argc)
			fail("missing value", 0);
		const char *v = argv[++i];
		if (!strcmp(a, "--exposure-us"))
			q.exposure = number(v);
		else if (!strcmp(a, "--gain"))
			q.gain = number(v);
		else if (!strcmp(a, "--max-age-ms"))
			q.max_age_ms = number(v);
		else if (!strcmp(a, "--out"))
			q.out = v;
		else if (!strcmp(a, "--roi")) {
			if (sscanf(v, "%lf,%lf,%lf,%lf", &q.rx, &q.ry, &q.rw, &q.rh) != 4 ||
			    !(q.rx >= 0 && q.ry >= 0 && q.rw > 0 && q.rh > 0) || q.rx + q.rw > 1.0001 ||
			    q.ry + q.rh > 1.0001)
				fail("bad roi", 0);
		} else
			fail("unknown option", 0);
	}
	if (!q.out || q.exposure <= 0)
		fail("--out and --exposure-us are required", 0);
	return q;
}

static ASI_CAMERA_INFO info;
static long w, h, min_us = 32, max_us = LONG_MAX, min_gain, max_gain = LONG_MAX;

/* Open the first camera on the wanted part of its sensor */
static void open_camera(const struct request *q)
{
	if (asi.count() < 1)
		fail("no camera", 0);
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
	w = clamp((long)(q->rw * (double)info.MaxWidth + 0.5), 64, info.MaxWidth) / 8 * 8;
	h = clamp((long)(q->rh * (double)info.MaxHeight + 0.5), 64, info.MaxHeight) / 2 * 2;
	long x = clamp((long)(q->rx * (double)info.MaxWidth), 0, info.MaxWidth - w) / 2 * 2;
	long y = clamp((long)(q->ry * (double)info.MaxHeight), 0, info.MaxHeight - h) / 2 * 2;
	if ((e = asi.format(id, (int)w, (int)h, 1, ASI_IMG_RAW16)) != ASI_SUCCESS)
		fail("image format refused", e);
	if ((e = asi.start_pos(id, (int)x, (int)y)) != ASI_SUCCESS)
		fail("image position refused", e);

	ASI_CONTROL_CAPS c;
	if (caps_of(id, ASI_EXPOSURE, &c)) {
		min_us = c.MinValue;
		max_us = c.MaxValue;
	}
	if (caps_of(id, ASI_GAIN, &c)) {
		min_gain = c.MinValue;
		max_gain = c.MaxValue;
	}
	/* Full ADC resolution, and a calm USB bus: thin cables and shared ports
	 * lose frames at full speed */
	set_if_present(id, ASI_HIGH_SPEED_MODE, 0);
	set_if_present(id, ASI_BANDWIDTHOVERLOAD, 40);
	/* The camera multiplies the red and blue pixels itself, even in RAW: 50 is
	 * x1. Its own default (95) nearly doubles the blue of the ASI294MC, black
	 * level included. White balance belongs to the development of the RAW. */
	set_if_present(id, ASI_WB_R, 50);
	set_if_present(id, ASI_WB_B, 50);
}

/* Exposure started ahead by --next */
static struct {
	int running;
	long exposure, gain;
} ahead;

/* The automatic exposure moves a little at every photo. An exposure started
 * ahead still serves when it is close (a third of a stop): its real settings
 * are reported, and the next one follows. */
static int close_enough(const struct request *q)
{
	double r = (double)q->exposure / (double)ahead.exposure, late = now() - exposure_end;
	return ahead.running && r < 1.3 && r > 1 / 1.3 && labs(q->gain - ahead.gain) <= 20 &&
	       late * 1000 <= (double)q->max_age_ms;
}

static void photo(struct request q)
{
	int e, id = info.CameraID;
	q.exposure = clamp(q.exposure, min_us, max_us);
	q.gain = clamp(q.gain, min_gain, max_gain);
	/* A hang inside the library: SIGALRM kills the process */
	alarm((unsigned)(q.exposure / 1000000 * 2 + 45));

	long size = w * h * 2;
	static unsigned char *buf;
	if (!buf && !(buf = malloc((size_t)size)))
		fail("out of memory", 0);
	double bias_mean = -1;
	retaken = 0;
	int chained = close_enough(&q);
	if (chained) {
		finish_exposure(id, ahead.exposure, buf, size);
	} else {
		if (ahead.running)
			asi.stop(id);
		if ((e = asi.set(id, ASI_GAIN, q.gain, ASI_FALSE)) != ASI_SUCCESS)
			fail("gain refused", e);
		expose(id, q.exposure, buf, size);
	}
	ahead.running = 0;
	double age = now() - exposure_end;

	long offset = -1, temp = LONG_MIN, got_gain = q.gain, got_us = q.exposure;
	ASI_BOOL is_auto;
	asi.get(id, ASI_OFFSET, &offset, &is_auto);
	if (asi.get(id, ASI_TEMPERATURE, &temp, &is_auto) != ASI_SUCCESS)
		temp = LONG_MIN;
	asi.get(id, ASI_GAIN, &got_gain, &is_auto);
	asi.get(id, ASI_EXPOSURE, &got_us, &is_auto);
	double mean = mean_of(buf, size);

	FILE *f = fopen(q.out, "wb");
	if (!f || fwrite(buf, 1, (size_t)size, f) != (size_t)size || fclose(f) != 0)
		fail("image not written", errno);
	if (q.bias) { /* the photo is written: its buffer is free */
		expose(id, min_us, buf, size);
		bias_mean = mean_of(buf, size);
	}
	if (q.next) {
		if (got_gain != q.gain && (e = asi.set(id, ASI_GAIN, q.gain, ASI_FALSE)) != ASI_SUCCESS)
			fail("gain refused", e);
		start_exposure(id, q.exposure);
		ahead.running = 1;
		ahead.exposure = q.exposure;
		ahead.gain = q.gain;
	} else if (!serving) {
		asi.close(id);
		opened = -1;
	}

	printf("{");
	print_info(&info);
	printf(",\"width\":%ld,\"height\":%ld,\"exposure_us\":%ld,\"gain\":%ld,\"offset\":%ld,\"mean\":%.3f,"
	       "\"age_ms\":%.0f,\"chained\":%s",
	       w, h, got_us, got_gain, offset, mean, age > 0 ? age * 1000 : 0, chained ? "true" : "false");
	if (temp != LONG_MIN)
		printf(",\"temp_c\":%.1f", (double)temp / 10);
	if (retaken)
		printf(",\"retaken\":%d", retaken);
	if (bias_mean >= 0)
		printf(",\"bias_us\":%ld,\"bias_mean\":%.3f", min_us, bias_mean);
	printf("}\n");
	fflush(stdout);
	alarm(0);
}

static int cmd_serve(void)
{
	char line[2 * PATH_MAX];
	size_t n = 0;
	serving = 1;
	while (!stopped) {
		struct pollfd p = {.fd = 0, .events = POLLIN};
		if (poll(&p, 1, 60000) <= 0)
			break; /* a minute without a request: leave the camera alone */
		ssize_t got = read(0, line + n, sizeof line - 1 - n);
		if (got <= 0)
			break;
		n += (size_t)got;
		if (line[n - 1] != '\n') {
			if (n == sizeof line - 1)
				fail("request too long", 0);
			continue;
		}
		line[n] = 0;
		n = 0;
		char *args[24];
		int count = 0;
		char *rest;
		for (char *t = strtok_r(line, " \n", &rest); t && count < 24; t = strtok_r(NULL, " \n", &rest))
			args[count++] = t;
		struct request q = parse(count, args);
		if (opened < 0)
			open_camera(&q);
		photo(q);
	}
	if (opened >= 0) {
		if (ahead.running)
			asi.stop(opened);
		asi.close(opened);
	}
	return 0;
}

static int cmd_reset(const char *bus, const char *device)
{
	char path[64];
	snprintf(path, sizeof path, "/dev/bus/usb/%03ld/%03ld", number(bus), number(device));
	int fd = open(path, O_WRONLY | O_CLOEXEC);
	if (fd < 0 || ioctl(fd, USBDEVFS_RESET, 0) < 0)
		fail("reset refused", errno);
	return 0;
}

int main(int argc, char **argv)
{
	struct sigaction sa;
	memset(&sa, 0, sizeof sa);
	sa.sa_handler = on_signal;
	sigaction(SIGTERM, &sa, NULL);
	sigaction(SIGINT, &sa, NULL);
	if (argc < 2) {
		fprintf(stderr, "asi: usage: aurion-asi list | capture ... | serve | reset\n");
		return 2;
	}
	if (!strcmp(argv[1], "reset") && argc == 4)
		return cmd_reset(argv[2], argv[3]);
	load();
	if (!strcmp(argv[1], "list"))
		return cmd_list();
	if (!strcmp(argv[1], "serve"))
		return cmd_serve();
	if (!strcmp(argv[1], "capture")) {
		/* Aurion gave up on this photo: free the camera too */
		prctl(PR_SET_PDEATHSIG, SIGTERM);
		struct request q = parse(argc - 2, argv + 2);
		q.next = 0;
		open_camera(&q);
		photo(q);
		return 0;
	}
	fprintf(stderr, "asi: unknown command\n");
	return 2;
}
