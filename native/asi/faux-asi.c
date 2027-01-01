/*
 * Fake ZWO library for the tests: a night sky seen by an "ASI585MC".
 * Same functions as libASICamera2.so, no hardware. $AURION_FAUX_ASI points to
 * a folder; files in it change the behaviour: "absente" (unplugged), "refus"
 * (permission), "perdue" (every frame lost), "une-perdue" (removed after one
 * lost frame), "bloquee" (the library never answers), "usb2", "mono", "carree"
 * (square sensor of the ASI676MC), "imx294" (ASI294MC: 4/3", 14 bits; size,
 * pixel and bits from the ZWO manual, pattern and highest gain assumed),
 * "noir-court" (black level higher in exposures under 1/100 s, as users of the
 * IMX294 report), "sature" (a full pixel reads 65535, low bits included).
 */
#define _DEFAULT_SOURCE
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "ASICamera2.h"

#define BLACK 200 /* 12-bit ADU */
#define BITS (flag("imx294") ? 14 : 12)
static long gain, exposure = 10000, w = 3840, h = 2160, org_x, org_y;
static double end;
/* Red and blue multiplied by the camera, defaults of the real library */
static long wb_r = 52, wb_b = 95;
#define SENSOR_W (flag("imx294") ? 4144 : flag("carree") ? 3552 : 3840)
#define SENSOR_H (flag("imx294") ? 2822 : flag("carree") ? 3552 : 2160)

static const char *flag_path(const char *name)
{
	static char p[4096];
	const char *d = getenv("AURION_FAUX_ASI");
	snprintf(p, sizeof p, "%s/%s", d ? d : "/nonexistent", name);
	return p;
}
static int flag(const char *name) { return access(flag_path(name), F_OK) == 0; }
static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

int ASIGetNumOfConnectedCameras(void) { return flag("absente") ? 0 : 1; }
ASI_ERROR_CODE ASIGetCameraProperty(ASI_CAMERA_INFO *i, int n)
{
	if (n != 0)
		return ASI_ERROR_INVALID_INDEX;
	memset(i, 0, sizeof *i);
	strcpy(i->Name, flag("mono") ? "ZWO ASI585MM" : flag("imx294") ? "ZWO ASI294MC" : flag("carree") ? "ZWO ASI676MC" : "ZWO ASI585MC");
	i->MaxWidth = SENSOR_W;
	i->MaxHeight = SENSOR_H;
	i->IsColorCam = flag("mono") ? ASI_FALSE : ASI_TRUE;
	i->BayerPattern = ASI_BAYER_RG;
	i->PixelSize = flag("imx294") ? 4.63 : flag("carree") ? 2.0 : 2.9;
	i->BitDepth = BITS;
	i->IsUSB3Host = flag("usb2") ? ASI_FALSE : ASI_TRUE;
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASIOpenCamera(int id) { (void)id; return flag("refus") ? ASI_ERROR_CAMERA_REMOVED : ASI_SUCCESS; }
ASI_ERROR_CODE ASIInitCamera(int id) { (void)id; return ASI_SUCCESS; }
ASI_ERROR_CODE ASICloseCamera(int id) { (void)id; return ASI_SUCCESS; }

static const struct { ASI_CONTROL_TYPE t; long min, max; } CAPS[] = {
	{ASI_GAIN, 0, 600}, {ASI_EXPOSURE, 32, 2000000000}, {ASI_OFFSET, 0, 80},
	{ASI_BANDWIDTHOVERLOAD, 40, 100}, {ASI_TEMPERATURE, -500, 1000}, {ASI_HIGH_SPEED_MODE, 0, 1},
	{ASI_WB_R, 1, 99}, {ASI_WB_B, 1, 99},
};
ASI_ERROR_CODE ASIGetNumOfControls(int id, int *n) { (void)id; *n = sizeof CAPS / sizeof *CAPS; return ASI_SUCCESS; }
ASI_ERROR_CODE ASIGetControlCaps(int id, int i, ASI_CONTROL_CAPS *c)
{
	(void)id;
	memset(c, 0, sizeof *c);
	c->ControlType = CAPS[i].t;
	c->MinValue = CAPS[i].min;
	c->MaxValue = CAPS[i].t == ASI_GAIN && flag("imx294") ? 570 : CAPS[i].max;
	c->IsWritable = CAPS[i].t == ASI_TEMPERATURE ? ASI_FALSE : ASI_TRUE;
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASIGetControlValue(int id, ASI_CONTROL_TYPE t, long *v, ASI_BOOL *a)
{
	(void)id;
	*a = ASI_FALSE;
	switch (t) {
	case ASI_GAIN: *v = gain; break;
	case ASI_EXPOSURE: *v = exposure; break;
	case ASI_OFFSET: *v = 10; break;
	case ASI_TEMPERATURE: *v = -125; break;
	default: return ASI_ERROR_INVALID_CONTROL_TYPE;
	}
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASISetControlValue(int id, ASI_CONTROL_TYPE t, long v, ASI_BOOL a)
{
	(void)id, (void)a;
	if (t == ASI_GAIN)
		gain = v;
	if (t == ASI_EXPOSURE)
		exposure = v;
	if (t == ASI_WB_R)
		wb_r = v;
	if (t == ASI_WB_B)
		wb_b = v;
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASISetROIFormat(int id, int ww, int hh, int bin, ASI_IMG_TYPE t)
{
	(void)id;
	if (ww % 8 || hh % 2 || ww > SENSOR_W || hh > SENSOR_H || bin != 1 || t != ASI_IMG_RAW16)
		return ASI_ERROR_INVALID_SIZE;
	w = ww;
	h = hh;
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASISetStartPos(int id, int x, int y)
{
	(void)id;
	if (x < 0 || y < 0 || x + w > SENSOR_W || y + h > SENSOR_H)
		return ASI_ERROR_OUTOF_BOUNDARY;
	org_x = x;
	org_y = y;
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASIStartExposure(int id, ASI_BOOL dark)
{
	(void)id, (void)dark;
	while (flag("bloquee"))
		sleep(1);
	end = now() + (double)exposure / 1e6;
	return ASI_SUCCESS;
}
ASI_ERROR_CODE ASIStopExposure(int id) { (void)id; return ASI_SUCCESS; }
ASI_ERROR_CODE ASIGetExpStatus(int id, ASI_EXPOSURE_STATUS *s)
{
	(void)id;
	if (flag("absente"))
		return ASI_ERROR_CAMERA_REMOVED;
	*s = now() < end ? ASI_EXP_WORKING : ASI_EXP_SUCCESS;
	if (*s == ASI_EXP_SUCCESS && (flag("perdue") || flag("une-perdue"))) {
		*s = ASI_EXP_FAILED;
		unlink(flag_path("une-perdue"));
	}
	return ASI_SUCCESS;
}
/* Sky brighter towards the horizon, a green band, stars, noise */
ASI_ERROR_CODE ASIGetDataAfterExp(int id, unsigned char *buf, long size)
{
	(void)id;
	if (size < w * h * 2)
		return ASI_ERROR_BUFFER_TOO_SMALL;
	uint16_t *p = (uint16_t *)(void *)buf;
	double light = (double)exposure / 1e6 * pow(10, (double)gain / 200);
	uint32_t r = 12345;
	/* A 14-bit converter counts 4 times finer: same sky, same place in 16 bits */
	int bits = BITS, finer = 1 << (bits - 12), top = (1 << bits) - 1;
	int black = BLACK + (flag("noir-court") && exposure < 10000 ? 50 : 0), full = flag("sature");
	for (long y = 0; y < h; y++)
		for (long x = 0; x < w; x++) {
			long sx = x + org_x, sy = y + org_y;
			int c = (int)((sy & 1) + (sx & 1)); /* RGGB: 0 red, 1 green, 2 blue */
			static const double sky[3] = {6, 10, 7};
			double v = sky[c] * (1 + (double)sy / 2160);
			double d = ((double)sy - 700) / 180;
			if (c == 1)
				v += 40 * exp(-d * d);
			long cx = sx % 240 - 120, cy = sy % 180 - 90;
			v += 900 * exp(-(double)(cx * cx + cy * cy) / 4.5);
			r = r * 1664525u + 1013904223u;
			v = finer * (black + v * light) + (double)(r >> 29) - 3.5;
			v *= c == 0 ? (double)wb_r / 50 : c == 2 ? (double)wb_b / 50 : 1;
			p[y * w + x] = (uint16_t)((int)(v < 0 ? 0 : v > top ? top : v) << (16 - bits));
			if (full && v >= top)
				p[y * w + x] = 65535;
		}
	return ASI_SUCCESS;
}
