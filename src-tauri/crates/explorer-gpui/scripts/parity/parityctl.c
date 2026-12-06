// parityctl: the visual-parity harness's input and output tool for its
// private headless cage compositor. It speaks two wlroots protocols that cage
// implements but this machine has no CLI for:
//
//   parityctl mode W H                 set every head's custom mode to WxH
//                                      (zwlr_output_manager_v1; the headless
//                                      backend starts at 1280x720)
//   parityctl pointer W H OP...        drive a virtual pointer
//                                      (zwlr_virtual_pointer_v1), where OP is
//                                      move X Y | click left|right | down B |
//                                      up B | dblclick | scroll DY | sleep MS
//
// It connects only to $WAYLAND_DISPLAY, which run_parity.py sets to the
// private cage socket and never to the user's session.
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <linux/input-event-codes.h>
#include <wayland-client.h>
#include "wlr-output-management-unstable-v1-client-protocol.h"
#include "wlr-virtual-pointer-unstable-v1-client-protocol.h"

static struct zwlr_output_manager_v1 *manager;
static struct zwlr_virtual_pointer_manager_v1 *vpm;
static struct zwlr_output_head_v1 *heads[16];
static int head_count;
static uint32_t serial;
static int done_seen, result;


static void mode_size(void *d, struct zwlr_output_mode_v1 *m, int32_t w, int32_t h) {}
static void mode_refresh(void *d, struct zwlr_output_mode_v1 *m, int32_t r) {}
static void mode_preferred(void *d, struct zwlr_output_mode_v1 *m) {}
static void mode_finished(void *d, struct zwlr_output_mode_v1 *m) {}
static const struct zwlr_output_mode_v1_listener mode_listener = {
    mode_size, mode_refresh, mode_preferred, mode_finished};

static void head_name(void *d, struct zwlr_output_head_v1 *h, const char *n) {}
static void head_desc(void *d, struct zwlr_output_head_v1 *h, const char *n) {}
static void head_phys(void *d, struct zwlr_output_head_v1 *h, int32_t w, int32_t hh) {}
static void head_mode(void *d, struct zwlr_output_head_v1 *h, struct zwlr_output_mode_v1 *m) {
    zwlr_output_mode_v1_add_listener(m, &mode_listener, NULL);
}
static void head_enabled(void *d, struct zwlr_output_head_v1 *h, int32_t e) {}
static void head_current(void *d, struct zwlr_output_head_v1 *h, struct zwlr_output_mode_v1 *m) {}
static void head_pos(void *d, struct zwlr_output_head_v1 *h, int32_t x, int32_t y) {}
static void head_transform(void *d, struct zwlr_output_head_v1 *h, int32_t t) {}
static void head_scale(void *d, struct zwlr_output_head_v1 *h, wl_fixed_t s) {}
static void head_finished(void *d, struct zwlr_output_head_v1 *h) {}
static const struct zwlr_output_head_v1_listener head_listener = {
    head_name, head_desc, head_phys, head_mode, head_enabled,
    head_current, head_pos, head_transform, head_scale, head_finished};

static void mgr_head(void *d, struct zwlr_output_manager_v1 *m, struct zwlr_output_head_v1 *h) {
    if (head_count < 16) heads[head_count++] = h;
    zwlr_output_head_v1_add_listener(h, &head_listener, NULL);
}
static void mgr_done(void *d, struct zwlr_output_manager_v1 *m, uint32_t s) {
    serial = s;
    done_seen = 1;
}
static void mgr_finished(void *d, struct zwlr_output_manager_v1 *m) {}
static const struct zwlr_output_manager_v1_listener mgr_listener = {mgr_head, mgr_done, mgr_finished};

static void cfg_ok(void *d, struct zwlr_output_configuration_v1 *c) { result = 1; }
static void cfg_failed(void *d, struct zwlr_output_configuration_v1 *c) { result = -1; }
static void cfg_cancelled(void *d, struct zwlr_output_configuration_v1 *c) { result = -2; }
static const struct zwlr_output_configuration_v1_listener cfg_listener = {cfg_ok, cfg_failed, cfg_cancelled};

static void global(void *d, struct wl_registry *r, uint32_t name, const char *iface, uint32_t ver) {
    if (strcmp(iface, zwlr_output_manager_v1_interface.name) == 0)
        manager = wl_registry_bind(r, name, &zwlr_output_manager_v1_interface, 1);
    else if (strcmp(iface, zwlr_virtual_pointer_manager_v1_interface.name) == 0)
        vpm = wl_registry_bind(r, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
}
static void global_remove(void *d, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener reg_listener = {global, global_remove};

static uint32_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint32_t)(ts.tv_sec * 1000 + ts.tv_nsec / 1000000);
}

static void nap(long ms) {
    struct timespec ts = {ms / 1000, (ms % 1000) * 1000000L};
    nanosleep(&ts, NULL);
}

static uint32_t button_code(const char *b) {
    if (strcmp(b, "right") == 0) return BTN_RIGHT;
    if (strcmp(b, "middle") == 0) return BTN_MIDDLE;
    return BTN_LEFT;
}

static int set_mode(struct wl_display *dpy, int w, int h) {
    if (!manager) { fprintf(stderr, "parityctl: no zwlr_output_manager_v1\n"); return 2; }
    zwlr_output_manager_v1_add_listener(manager, &mgr_listener, NULL);
    while (!done_seen && wl_display_dispatch(dpy) != -1) {}
    if (head_count == 0) { fprintf(stderr, "parityctl: no heads\n"); return 2; }
    struct zwlr_output_configuration_v1 *cfg = zwlr_output_manager_v1_create_configuration(manager, serial);
    zwlr_output_configuration_v1_add_listener(cfg, &cfg_listener, NULL);
    for (int i = 0; i < head_count; i++) {
        struct zwlr_output_configuration_head_v1 *ch = zwlr_output_configuration_v1_enable_head(cfg, heads[i]);
        zwlr_output_configuration_head_v1_set_custom_mode(ch, w, h, 0);
        zwlr_output_configuration_head_v1_set_position(ch, 0, 0);
        zwlr_output_configuration_head_v1_set_scale(ch, wl_fixed_from_int(1));
    }
    zwlr_output_configuration_v1_apply(cfg);
    while (result == 0 && wl_display_dispatch(dpy) != -1) {}
    if (result != 1) { fprintf(stderr, "parityctl: mode %dx%d refused (%d)\n", w, h, result); return 3; }
    return 0;
}

static int run_pointer(struct wl_display *dpy, int w, int h, int argc, char **argv) {
    if (!vpm) { fprintf(stderr, "parityctl: no zwlr_virtual_pointer_manager_v1\n"); return 2; }
    struct zwlr_virtual_pointer_v1 *p = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(vpm, NULL);
    for (int i = 0; i < argc; i++) {
        const char *op = argv[i];
        if (strcmp(op, "move") == 0 && i + 2 < argc) {
            int x = atoi(argv[++i]), y = atoi(argv[++i]);
            zwlr_virtual_pointer_v1_motion_absolute(p, now_ms(), x, y, w, h);
            zwlr_virtual_pointer_v1_frame(p);
        } else if ((strcmp(op, "click") == 0 || strcmp(op, "down") == 0 || strcmp(op, "up") == 0) && i + 1 < argc) {
            uint32_t b = button_code(argv[++i]);
            // Clients drop a press that lands before they have handled the
            // motion that entered their surface: give them time first, and
            // hold the button like a hand would.
            if (strcmp(op, "click") == 0) { wl_display_roundtrip(dpy); nap(250); }
            if (strcmp(op, "up") != 0) {
                zwlr_virtual_pointer_v1_button(p, now_ms(), b, WL_POINTER_BUTTON_STATE_PRESSED);
                zwlr_virtual_pointer_v1_frame(p);
            }
            if (strcmp(op, "click") == 0) { wl_display_roundtrip(dpy); nap(150); }
            if (strcmp(op, "down") != 0) {
                zwlr_virtual_pointer_v1_button(p, now_ms(), b, WL_POINTER_BUTTON_STATE_RELEASED);
                zwlr_virtual_pointer_v1_frame(p);
            }
        } else if (strcmp(op, "dblclick") == 0) {
            for (int k = 0; k < 2; k++) {
                zwlr_virtual_pointer_v1_button(p, now_ms(), BTN_LEFT, WL_POINTER_BUTTON_STATE_PRESSED);
                zwlr_virtual_pointer_v1_frame(p);
                wl_display_roundtrip(dpy); nap(30);
                zwlr_virtual_pointer_v1_button(p, now_ms(), BTN_LEFT, WL_POINTER_BUTTON_STATE_RELEASED);
                zwlr_virtual_pointer_v1_frame(p);
                wl_display_roundtrip(dpy); nap(60);
            }
        } else if (strcmp(op, "scroll") == 0 && i + 1 < argc) {
            double dy = atof(argv[++i]);
            zwlr_virtual_pointer_v1_axis(p, now_ms(), WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_double(dy));
            zwlr_virtual_pointer_v1_frame(p);
        } else if (strcmp(op, "sleep") == 0 && i + 1 < argc) {
            wl_display_roundtrip(dpy);
            nap(atol(argv[++i]));
        } else {
            fprintf(stderr, "parityctl: bad pointer op '%s'\n", op);
            return 2;
        }
        wl_display_roundtrip(dpy);
    }
    zwlr_virtual_pointer_v1_destroy(p);
    wl_display_roundtrip(dpy);
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: parityctl mode W H | parityctl pointer W H OP...\n");
        return 2;
    }
    if (!getenv("WAYLAND_DISPLAY") || getenv("HYPRLAND_INSTANCE_SIGNATURE")) {
        fprintf(stderr, "parityctl: refusing to run outside the private compositor env\n");
        return 4;
    }
    struct wl_display *dpy = wl_display_connect(NULL);
    if (!dpy) { fprintf(stderr, "parityctl: cannot connect\n"); return 2; }
    struct wl_registry *reg = wl_display_get_registry(dpy);
    wl_registry_add_listener(reg, &reg_listener, NULL);
    wl_display_roundtrip(dpy);
    int w = atoi(argv[2]), h = atoi(argv[3]);
    int rc = strcmp(argv[1], "mode") == 0 ? set_mode(dpy, w, h)
           : strcmp(argv[1], "pointer") == 0 ? run_pointer(dpy, w, h, argc - 4, argv + 4)
           : 2;
    wl_display_disconnect(dpy);
    return rc;
}
