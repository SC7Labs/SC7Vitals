// Private Sway fixture for cosmic_files_parity_tests.sh --drag and workspace_drag.py.
// No default display, host input devices or externally supplied coordinates.
#define _GNU_SOURCE
#include <linux/input-event-codes.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#include "virtual-pointer.h"

static struct wl_display *display;
static struct zwlr_virtual_pointer_manager_v1 *manager;
static struct zwlr_virtual_pointer_v1 *pointer;
static unsigned width = 1480;

// Only connect to the Sway sibling started by this same test shell.
// Check the actual socket's peer credentials before issuing Wayland requests.
static struct wl_display *test_display(pid_t server) {
    const char *runtime = getenv("XDG_RUNTIME_DIR");
    const char *backend = getenv("WLR_BACKENDS");
    const char *socket_name = getenv("WAYLAND_DISPLAY");
    if (server <= 1 || !runtime || !backend || strcmp(backend, "headless") ||
        !socket_name || strncmp(socket_name, "wayland-", 8) || strchr(socket_name, '/'))
        return NULL;
    char path[64], line[128];
    snprintf(path, sizeof(path), "/proc/%d/status", server);
    FILE *status = fopen(path, "r");
    if (!status) return NULL;
    pid_t parent = -1;
    char name[32] = "";
    while (fgets(line, sizeof(line), status)) {
        if (sscanf(line, "Name: %31s", name) == 1) continue;
        if (sscanf(line, "PPid: %d", &parent) == 1) break;
    }
    fclose(status);
    if (strcmp(name, "sway") || parent != getppid()) return NULL;

    struct sockaddr_un addr = {.sun_family = AF_UNIX};
    int n = snprintf(addr.sun_path, sizeof(addr.sun_path), "%s/%s", runtime, socket_name);
    if (n < 0 || (size_t)n >= sizeof(addr.sun_path)) return NULL;
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    struct ucred peer;
    socklen_t len = sizeof(peer);
    if (fd < 0 || connect(fd, (struct sockaddr *)&addr, sizeof(addr)) ||
        getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &peer, &len) ||
        peer.pid != server || peer.uid != getuid()) {
        if (fd >= 0) close(fd);
        return NULL;
    }
    return wl_display_connect_to_fd(fd);
}

static void added(void *data, struct wl_registry *registry, uint32_t id,
                  const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    if (!strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name))
        manager = wl_registry_bind(registry, id, &zwlr_virtual_pointer_manager_v1_interface, 1);
}

static void removed(void *data, struct wl_registry *registry, uint32_t id) {
    (void)data;
    (void)registry;
    (void)id;
}

static uint32_t now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint32_t)((uint64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000);
}

static void step(unsigned ms) {
    zwlr_virtual_pointer_v1_frame(pointer);
    if (wl_display_roundtrip(display) < 0) exit(1);
    usleep(ms * 1000);
}

static void move(int x, int y) {
    zwlr_virtual_pointer_v1_motion_absolute(pointer, now(), x, y, width, 900);
}

static void drag(int x1, int y1, int x2, int y2) {
    // Approach through the source row before pressing. A new pointer only
    // receives an enter event when crossing back into a nested output.
    if (width == 2960) {
        move(x1 + 12, y1 + 4);
        step(100);
        move(x1 + 4, y1 + 2);
        step(100);
    }
    move(x1, y1);
    step(300);
    zwlr_virtual_pointer_v1_button(pointer, now(), BTN_LEFT, WL_POINTER_BUTTON_STATE_PRESSED);
    step(250);
    for (int i = 1; i <= 28; i++) {
        move(x1 + (x2 - x1) * i / 28, y1 + (y2 - y1) * i / 28);
        step(35);
    }
    usleep(300000);
    zwlr_virtual_pointer_v1_button(pointer, now(), BTN_LEFT, WL_POINTER_BUTTON_STATE_RELEASED);
    step(400);
}

int main(int argc, char **argv) {
    if (argc != 3 || !(display = test_display(atoi(argv[1])))) {
        fprintf(stderr, "Expected a private Sway child of the test script\n");
        return 2;
    }
    alarm(60);
    struct wl_registry *registry = wl_display_get_registry(display);
    const struct wl_registry_listener listener = {added, removed};
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !manager) {
        fprintf(stderr, "Private compositor lacks wlr-virtual-pointer-v1\n");
        return 1;
    }
    pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    if (wl_display_roundtrip(display) < 0) return 1;
    usleep(200000);
    if (!strcmp(argv[2], "seat")) {
        // Keep pointer capability available while both applications initialize.
        while (wl_display_dispatch(display) >= 0) {}
        return 0;
    }
    // The workspace test puts the nested compositor on the left and another
    // copy of Files on the right of a double-width headless output.
    if (!strncmp(argv[2], "workspace-", 10)) width = 2960;
    if (!strcmp(argv[2], "outgoing")) drag(340, 312, 1320, 450);
    else if (!strcmp(argv[2], "incoming")) drag(1150, 142, 450, 425);
    else if (!strcmp(argv[2], "workspace-files-out")) drag(1150, 120, 2600, 500);
    else if (!strcmp(argv[2], "workspace-files-in")) drag(1900, 142, 1320, 330);
    else if (!strcmp(argv[2], "workspace-save")) drag(340, 312, 2600, 500);
    else if (!strcmp(argv[2], "workspace-replay")) drag(1900, 142, 430, 320);
    else if (!strcmp(argv[2], "workspace-inner")) drag(1150, 120, 430, 320);
    else return 2;
    zwlr_virtual_pointer_v1_destroy(pointer);
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return 0;
}
