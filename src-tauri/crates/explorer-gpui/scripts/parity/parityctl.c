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
//   parityctl hold W H                 hold one virtual keyboard
//                                      (zwp_virtual_keyboard_v1) and one
//                                      virtual pointer for a whole scene, and
//                                      run pointer OP lines read from stdin
//                                      on that pointer ("ok"/"err" per line)
//
// Why hold (TILES-R1): the cage has no input devices but the virtual ones,
// so when a one-shot wtype or `parityctl pointer` exits, the seat loses its
// keyboard or pointer capability and wlroots sends wl_keyboard.leave or
// wl_pointer.leave. GPUI's Wayland window is active only while it holds
// keyboard focus (no caret otherwise) and ignores motion until a new enter.
// A held keyboard and pointer keep both capabilities for the scene.
//
// It connects only to $WAYLAND_DISPLAY, which run_parity.py sets to the
// private cage socket and never to the user's session.
#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <linux/input-event-codes.h>
#include <wayland-client.h>
#include "wlr-output-management-unstable-v1-client-protocol.h"
#include "wlr-virtual-pointer-unstable-v1-client-protocol.h"
#include "virtual-keyboard-unstable-v1-client-protocol.h"

static struct zwlr_output_manager_v1 *manager;
static struct zwlr_virtual_pointer_manager_v1 *vpm;
static struct zwp_virtual_keyboard_manager_v1 *vkm;
static struct wl_seat *seat;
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
    else if (strcmp(iface, zwp_virtual_keyboard_manager_v1_interface.name) == 0)
        vkm = wl_registry_bind(r, name, &zwp_virtual_keyboard_manager_v1_interface, 1);
    else if (strcmp(iface, wl_seat_interface.name) == 0 && !seat)
        seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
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

// Runs pointer OPs on `p`; returns 0, or 2 on a bad op.
static int pointer_ops(struct wl_display *dpy, struct zwlr_virtual_pointer_v1 *p, int w, int h,
                       int argc, char **argv) {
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
    return 0;
}

static int run_pointer(struct wl_display *dpy, int w, int h, int argc, char **argv) {
    if (!vpm) { fprintf(stderr, "parityctl: no zwlr_virtual_pointer_manager_v1\n"); return 2; }
    struct zwlr_virtual_pointer_v1 *p = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(vpm, NULL);
    int rc = pointer_ops(dpy, p, w, h, argc, argv);
    zwlr_virtual_pointer_v1_destroy(p);
    wl_display_roundtrip(dpy);
    return rc;
}

// The held keyboard never types (wtype does, with its own keymap); it only
// keeps the seat's keyboard capability. A keyboard must still carry a
// keymap before the compositor hands it to clients: the plain US layout.
static const char KEYMAP[] =
    "xkb_keymap {\n"
    "  xkb_keycodes { include \"evdev+aliases(qwerty)\" };\n"
    "  xkb_types { include \"complete\" };\n"
    "  xkb_compat { include \"complete\" };\n"
    "  xkb_symbols { include \"pc+us+inet(evdev)\" };\n"
    "};\n";

static int upload_keymap(struct zwp_virtual_keyboard_v1 *kb) {
    size_t size = sizeof(KEYMAP);  // the trailing NUL included, as xkbcommon expects
    int fd = memfd_create("parityctl-keymap", MFD_CLOEXEC);
    if (fd < 0) return -1;
    if (write(fd, KEYMAP, size) != (ssize_t)size) { close(fd); return -1; }
    zwp_virtual_keyboard_v1_keymap(kb, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, size);
    close(fd);
    return 0;
}

// Splits `line` on whitespace into at most `max` words.
static int split_words(char *line, char **words, int max) {
    int n = 0;
    for (char *tok = strtok(line, " \t\r\n"); tok && n < max; tok = strtok(NULL, " \t\r\n")) words[n++] = tok;
    return n;
}

static int run_hold(struct wl_display *dpy, int w, int h) {
    if (!vpm || !vkm || !seat) {
        fprintf(stderr, "parityctl: hold needs zwlr_virtual_pointer_manager_v1, "
                        "zwp_virtual_keyboard_manager_v1 and wl_seat\n");
        return 2;
    }
    struct zwp_virtual_keyboard_v1 *kb = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(vkm, seat);
    if (upload_keymap(kb) != 0) { fprintf(stderr, "parityctl: keymap upload failed\n"); return 2; }
    struct zwlr_virtual_pointer_v1 *p = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(vpm, seat);
    if (wl_display_roundtrip(dpy) == -1) return 2;
    printf("ready\n");
    fflush(stdout);
    // One command line at a time. Between lines, keep reading the display so
    // the compositor's events never back up; stdin's EOF (the harness closed
    // the pipe or died) ends the hold.
    char line[4096];
    size_t len = 0;
    int rc = 0;
    struct pollfd fds[2] = {{STDIN_FILENO, POLLIN, 0}, {wl_display_get_fd(dpy), POLLIN, 0}};
    for (;;) {
        wl_display_flush(dpy);
        if (poll(fds, 2, -1) < 0) {
            if (errno == EINTR) continue;
            rc = 2;
            break;
        }
        if (fds[1].revents & (POLLERR | POLLHUP)) { rc = 2; break; }
        if ((fds[1].revents & POLLIN) && wl_display_dispatch(dpy) == -1) { rc = 2; break; }
        if (!(fds[0].revents & (POLLIN | POLLHUP))) continue;
        ssize_t got = read(STDIN_FILENO, line + len, sizeof(line) - 1 - len);
        if (got <= 0) break;
        len += (size_t)got;
        line[len] = '\0';
        char *nl;
        while ((nl = strchr(line, '\n')) != NULL) {
            *nl = '\0';
            char *words[256];
            int n = split_words(line, words, 256);
            int op_rc = n > 0 ? pointer_ops(dpy, p, w, h, n, words) : 0;
            fputs(op_rc == 0 ? "ok\n" : "err\n", stdout);
            fflush(stdout);
            size_t used = (size_t)(nl - line) + 1;
            memmove(line, nl + 1, len - used + 1);
            len -= used;
        }
        if (len == sizeof(line) - 1) { fprintf(stderr, "parityctl: command line too long\n"); rc = 2; break; }
    }
    zwlr_virtual_pointer_v1_destroy(p);
    zwp_virtual_keyboard_v1_destroy(kb);
    wl_display_roundtrip(dpy);
    return rc;
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: parityctl mode W H | parityctl pointer W H OP... | parityctl hold W H\n");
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
           : strcmp(argv[1], "hold") == 0 ? run_hold(dpy, w, h)
           : 2;
    wl_display_disconnect(dpy);
    return rc;
}
