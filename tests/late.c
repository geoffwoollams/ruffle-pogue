/* Loaded into the program (LD_PRELOAD): libdecor is late to read what the desktop sends, so that another thread has read it first, each time.
 * It says in LATE_FILE that it was. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct wl_display;

int wl_display_prepare_read(struct wl_display *display)
{
	static int (*prepare)(struct wl_display *), (*flush)(struct wl_display *), times;
	Dl_info from;
	if (!prepare)
	{
		void *wayland = dlopen("libwayland-client.so.0", RTLD_LAZY);
		flush = (int (*)(struct wl_display *))dlsym(wayland, "wl_display_flush");
		prepare = (int (*)(struct wl_display *))dlsym(wayland, "wl_display_prepare_read");
	}
	if (times < 20 && dladdr(__builtin_return_address(0), &from) && from.dli_fname && strstr(from.dli_fname, "libdecor"))
	{
		const char *name = getenv("LATE_FILE");
		FILE *file = name ? fopen(name, "a") : NULL;
		times++;
		flush(display);
		usleep(300000);
		if (file)
		{
			fputs("late\n", file);
			fclose(file);
		}
	}
	return prepare(display);
}
