// Answers for made-up controllers, for tests/players.py. A socket in /dev/input stands in for each: what is written to it are a
// controller's events, and what comes back is what the program tells the controller. Preloaded, so that only that program has them.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/input.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

enum { FILES = 4096 };
static int s_number[FILES]; // of the node that is open here, or 0

static int node(const char *path) { return strncmp(path, "/dev/input/event", 16) ? 0 : atoi(path + 16); }

static int open_node(const char *path, int flags)
{
    struct sockaddr_un at = {.sun_family = AF_UNIX};
    int file = socket(AF_UNIX, SOCK_STREAM | (flags & O_CLOEXEC ? SOCK_CLOEXEC : 0), 0);
    snprintf(at.sun_path, sizeof at.sun_path, "%s", path);
    if (file < 0 || file >= FILES || connect(file, (struct sockaddr *)&at, sizeof at))
    {
        if (file >= 0) close(file);
        errno = ENODEV;
        return -1;
    }
    if (flags & O_NONBLOCK) fcntl(file, F_SETFL, O_NONBLOCK);
    s_number[file] = node(path);
    return file;
}

#define OPEN(name)                                                      \
    int name(const char *path, int flags, ...)                          \
    {                                                                   \
        static int (*real)(const char *, int, ...);                     \
        va_list more;                                                   \
        mode_t mode;                                                    \
        va_start(more, flags), mode = va_arg(more, mode_t), va_end(more); \
        if (node(path)) return open_node(path, flags);                  \
        if (!real) *(void **)&real = dlsym(RTLD_NEXT, #name);           \
        return real(path, flags, mode);                                 \
    }
OPEN(open)
OPEN(open64)

#define STAT(name, type)                                                \
    int name(int file, struct type *info)                               \
    {                                                                   \
        static int (*real)(int, struct type *);                         \
        int result;                                                     \
        if (!real) *(void **)&real = dlsym(RTLD_NEXT, #name);           \
        result = real(file, info);                                      \
        if (!result && file >= 0 && file < FILES && s_number[file]) info->st_rdev = 0xD00 + s_number[file]; \
        return result;                                                  \
    }
STAT(fstat, stat)
STAT(fstat64, stat64)

#define STAT_PATH(name, type)                                           \
    int name(const char *restrict path, struct type *restrict info)     \
    {                                                                   \
        static int (*real)(const char *, struct type *);                \
        int result;                                                     \
        if (!real) *(void **)&real = dlsym(RTLD_NEXT, #name);           \
        result = real(path, info);                                      \
        if (!result && node(path)) info->st_rdev = 0xD00 + node(path);  \
        return result;                                                  \
    }
STAT_PATH(stat, stat)
STAT_PATH(stat64, stat64)

int close(int file)
{
    static int (*real)(int);
    if (!real) *(void **)&real = dlsym(RTLD_NEXT, "close");
    if (file >= 0 && file < FILES) s_number[file] = 0;
    return real(file);
}

static void set(void *bits, int bit) { ((unsigned char *)bits)[bit / 8] |= 1 << bit % 8; }

static int answer(int number, unsigned long request, void *data)
{
    static const int buttons[] = {BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST, BTN_TL, BTN_TR, BTN_SELECT, BTN_START, BTN_MODE, BTN_THUMBL, BTN_THUMBR};
    static const int axes[] = {ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y};
    const unsigned what = _IOC_NR(request), size = _IOC_SIZE(request);
    if (_IOC_TYPE(request) != 'E') return errno = EINVAL, -1;
    if (request == EVIOCSFF) return ((struct ff_effect *)data)->id = 0;
    if (_IOC_DIR(request) != _IOC_READ) return 0;
    memset(data, 0, size);
    if (request == EVIOCGID) *(struct input_id *)data = (struct input_id){BUS_USB, 0x1209, number < 50 ? 1 : 2, 1}; // from 50 on another model
    else if (what == _IOC_NR(EVIOCGNAME(0))) return snprintf(data, size, "Made-up Pad") + 1;
    else if (what >= 0x40 && what < 0x40 + ABS_CNT)
    {
        const int axis = (int)what - 0x40, hat = axis >= ABS_HAT0X, trigger = axis == ABS_Z || axis == ABS_RZ;
        *(struct input_absinfo *)data = (struct input_absinfo){.minimum = hat ? -1 : trigger ? 0 : -32768, .maximum = hat ? 1 : trigger ? 255 : 32767};
    }
    else if (what == 0x20) set(data, EV_KEY), set(data, EV_ABS), set(data, EV_FF);
    else if (what == 0x20 + EV_KEY) for (unsigned i = 0; i < sizeof buttons / sizeof *buttons; ++i) set(data, buttons[i]);
    else if (what == 0x20 + EV_ABS) for (unsigned i = 0; i < sizeof axes / sizeof *axes; ++i) set(data, axes[i]);
    else if (what == 0x20 + EV_FF) set(data, FF_RUMBLE);
    return (int)size;
}

int ioctl(int file, unsigned long request, ...)
{
    static int (*real)(int, unsigned long, ...);
    va_list more;
    void *data;
    va_start(more, request), data = va_arg(more, void *), va_end(more);
    if (file >= 0 && file < FILES && s_number[file]) return answer(s_number[file], request, data);
    if (!real) *(void **)&real = dlsym(RTLD_NEXT, "ioctl");
    return real(file, request, data);
}
