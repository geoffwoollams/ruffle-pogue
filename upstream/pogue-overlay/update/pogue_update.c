/* LGPL-3.0-or-later. Beside the program's folder FOLDER, all of this is in .FOLDER.update, which is gone at the end:
 *     lock      held for as long as an update is at work
 *     archive   the download
 *     new       what was in it, and then the old release, until it is deleted
 * What an update that was ended by force leaves of it, the next one deletes. */
#define _GNU_SOURCE
#include "pogue_update.h"

#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <ftw.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#if defined(__aarch64__)
#define ARCH "aarch64"
#else
#define ARCH "x86_64"
#endif
#ifndef RENAME_EXCHANGE
#define RENAME_EXCHANGE 2
#endif

#define OWNER "https://github.com/geoffwoollams/"
#define LARGEST (1024L << 20)   /* a release */
#define URL 8192                /* GitHub's addresses of files are long: they are signed */
#define TAG 64

typedef struct Work {
    const char *name;
    char folder[PATH_MAX];      /* the program's */
    char parent[PATH_MAX];
    char beside[PATH_MAX];      /* .FOLDER.update */
    int lock;
} Work;

static volatile sig_atomic_t told_to_stop;

static void stop(int signal)
{
    (void)signal;
    told_to_stop = 1;
}

__attribute__((format(printf, 2, 3))) static void say(const Work *w, const char *format, ...)
{
    va_list args;
    va_start(args, format);
    fprintf(stderr, "%s: ", w->name);
    vfprintf(stderr, format, args);
    fputc('\n', stderr);
    va_end(args);
}
/* (an expression: false, once it is said) */
#define FAIL(...) (say(__VA_ARGS__), false)

__attribute__((format(printf, 3, 4))) static bool put(char *to, size_t size, const char *format, ...)
{
    va_list args;
    va_start(args, format);
    int length = vsnprintf(to, size, format, args);
    va_end(args);
    return length >= 0 && (size_t)length < size;
}

static bool ends_with(const char *text, const char *end)
{
    size_t a = strlen(text), b = strlen(end);
    return a >= b && !strcmp(text + a - b, end);
}

/* ---- versions */

/* The number of a release, or 0. A build of one's own goes by the release before it: xbox-pogue2-5-g0123abc */
static long number(const char *version)
{
    const char *at = NULL;
    for (const char *p = version; (p = strstr(p, "-pogue")); p++) at = p + 6;
    return at && isdigit((unsigned char)*at) ? strtol(at, NULL, 10) : 0;
}

/* It goes into addresses and messages. */
static bool is_tag(const char *tag)
{
    size_t length = strlen(tag), digits = 0;
    if (length >= TAG || strspn(tag, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-") != length || strstr(tag, "..")) return false;
    while (digits < length && isdigit((unsigned char)tag[length - 1 - digits])) digits++;
    return digits && digits < 9 && length - digits >= 6 && !memcmp(tag + length - digits - 6, "-pogue", 6);
}

/* ---- other programs */

static bool have(const char *program)
{
    const char *path = getenv("PATH");
    char *all = strdup(path ? path : "/usr/bin:/bin"), *rest = all, *folder, file[PATH_MAX];
    bool found = false;
    while (all && !found && (folder = strsep(&rest, ":")))
        found = put(file, sizeof file, "%s/%s", *folder ? folder : ".", program) && !access(file, X_OK);
    free(all);
    return found;
}

typedef struct Run {
    const char *in;     /* a file for its stdin */
    char *said;         /* what it writes goes here, */
    size_t size;
    bool errors;        /* and this is what it writes to stderr, */
    bool quiet;         /* or that is thrown away */
    rlim_t largest;     /* a file it writes */
    int seconds;        /* it is ended then */
} Run;

/* Its exit status; -1 if it was ended, or couldn't start. */
static int run(char *const argv[], Run r)
{
    int pipes[2] = {-1, -1}, status;
    if (r.said) {
        r.said[0] = 0;
        if (pipe2(pipes, O_CLOEXEC)) return -1;
    }
    pid_t parent = getpid(), child = fork();
    if (!child) {
        prctl(PR_SET_PDEATHSIG, SIGKILL);
        if (getppid() != parent) _exit(127);
        signal(SIGPIPE, SIG_DFL), signal(SIGINT, SIG_DFL), signal(SIGTERM, SIG_DFL), signal(SIGHUP, SIG_DFL);
        signal(SIGXFSZ, SIG_IGN);   /* (it is told that the file is too large) */
        if (r.largest) setrlimit(RLIMIT_FSIZE, &(struct rlimit){r.largest, r.largest});
        setenv("LC_ALL", "C", 1);
        unsetenv("TAR_OPTIONS");
        int null = open("/dev/null", O_RDWR), in = r.in ? open(r.in, O_RDONLY) : null;
        if (null < 0 || in < 0) _exit(127);
        dup2(in, 0);
        dup2(r.said && !r.errors ? pipes[1] : null, 1);
        if (r.errors || r.quiet) dup2(r.errors ? pipes[1] : null, 2);
        execvp(argv[0], argv);
        _exit(127);
    }
    if (r.said) close(pipes[1]);
    if (child < 0) {
        if (r.said) close(pipes[0]);
        return -1;
    }
    size_t length = 0;
    bool reading = r.said, ended = false;
    time_t until = time(NULL) + r.seconds;
    while (true) {
        if (!ended && (told_to_stop || (r.seconds && time(NULL) > until))) {
            kill(child, told_to_stop ? SIGTERM : SIGKILL);
            ended = true;
        }
        if (reading) {
            struct pollfd p = {pipes[0], POLLIN, 0};
            if (poll(&p, 1, 200) <= 0) continue;
            char more[4096];
            ssize_t got = read(pipes[0], more, sizeof more);
            if (got < 0 && errno == EINTR) continue;
            if (got <= 0) reading = false;
            /* (the end is what counts, if it is too much) */
            for (ssize_t i = 0; i < got; i++) {
                if (length == r.size - 1) memmove(r.said, r.said + r.size / 2, length -= r.size / 2);
                r.said[length++] = more[i];
            }
            r.said[length] = 0;
            continue;
        }
        pid_t done = waitpid(child, &status, WNOHANG);
        if (done == child) break;
        if (done < 0 && errno != EINTR) {
            status = -1;
            break;
        }
        nanosleep(&(struct timespec){0, 20000000}, NULL);
    }
    if (r.said) close(pipes[0]);
    return status != -1 && !ended && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}
#define RUN(options, ...) run((char *[]){__VA_ARGS__, NULL}, (Run){options})
#define WITH(...) __VA_ARGS__

/* ---- downloads */

/* GitHub's own: https, no user name or port in it, and github.com or where it keeps files. */
static bool is_githubs(const char *url)
{
    if (strncmp(url, "https://", 8)) return false;
    const char *host = url + 8;
    size_t length = strcspn(host, "/?#");
    static const char files[] = ".githubusercontent.com";
    if (length != strspn(host, "abcdefghijklmnopqrstuvwxyz0123456789.-")) return false;
    return (length == 10 && !memcmp(host, "github.com", 10)) || (length >= sizeof files && !memcmp(host + length - (sizeof files - 1), files, sizeof files - 1));
}

/* One answer: its status and where it leads, if it does. What comes with it is in the file `to`. */
static int ask(const Work *w, const char *url, const char *to, long largest, bool shown, char *leads)
{
    int code = 0;
    char size[24], said[65536];     /* (wget says all of the answer's head) */
    snprintf(size, sizeof size, "%ld", largest);
    leads[0] = 0;
    /* (some versions of curl can't try again with /dev/null) */
    /* (-q and --no-config: what the player set for other downloads doesn't count here) */
    if (have("curl")) {
        int status = RUN(WITH(.said = said, .size = sizeof said, .largest = (rlim_t)largest), "curl", "-q", shown ? "--progress-bar" : "-sS", "--proto", "=https",
            "--max-redirs", "0", "--connect-timeout", "20", "--speed-limit", "100", "--speed-time", "60", "--retry", strcmp(to, "/dev/null") ? "3" : "0", "--retry-max-time", "60",
            "--max-filesize", size, "-o", (char *)to, "-w", "%{http_code} %{redirect_url}", "--", (char *)url);
        if (status == 0 && sscanf(said, "%d %8191s", &code, leads) >= 1) return code;
        struct stat s;
        if (status == 63 || (status == 23 && !stat(to, &s) && s.st_size >= largest)) say(w, "what GitHub sends is too large to be a release");
        else if (status == 23) say(w, "the download can't be written to %s: is the disk full?", w->parent);
        else if (!told_to_stop) say(w, "GitHub can't be reached: try again later");
        return 0;
    }
    int status = RUN(WITH(.said = said, .size = sizeof said, .errors = true, .largest = (rlim_t)largest), "wget", "--no-config", "--no-hsts", "-nv", "-S",
        "--max-redirect=0", "--timeout=60", "--tries=3", "-O", (char *)to, "--", (char *)url);
    for (char *line = said, *next; line; line = next) {
        if ((next = strchr(line, '\n'))) *next++ = 0;
        line += strspn(line, " ");
        if (!strncmp(line, "HTTP/", 5)) sscanf(line, "%*s %d", &code), leads[0] = 0;
        else if (!strncasecmp(line, "Location: ", 10)) sscanf(line + 10, "%8191s", leads);
    }
    /* (8: the server's answer wasn't the file) */
    if (code && (status == 0 || status == 8)) return code;
    if (status == 3) say(w, "the download can't be written to %s: is the disk full?", w->parent);
    else if (!told_to_stop) say(w, "GitHub can't be reached: try again later");
    return 0;
}

/* Follows an address to a file, or, with `tag`, to the release it leads to. */
static bool fetch(const Work *w, const char *from, const char *to, long largest, bool shown, char *tag)
{
    char url[URL], leads[URL];
    put(url, sizeof url, "%s", from);
    for (int i = 0; i < 6; i++) {
        /* (the first address only leads on) */
        int code = ask(w, url, to, largest, shown && i, leads);
        if (!code) return false;
        if (code == 200 && !tag) return true;
        if (code == 429 || code == 403) return FAIL(w, "GitHub has had too many questions from this network: try again later");
        if (code == 404) return FAIL(w, "GitHub doesn't have it: %s", from);
        if (code < 300 || code > 399 || !leads[0]) return FAIL(w, "GitHub can't give it now (%d): try again later", code);
        if (!is_githubs(leads)) return FAIL(w, "GitHub's answer leads somewhere else, so it isn't followed: %.200s", leads);
        char *release = strstr(leads, "/releases/tag/");
        if (tag && release) {
            release += strlen("/releases/tag/");
            return is_tag(release) ? put(tag, TAG, "%s", release) : FAIL(w, "GitHub's answer isn't a release of %s: %.200s", w->name, leads);
        }
        if (tag && ends_with(leads, "/releases")) return FAIL(w, "%s has no release yet", w->name);
        memcpy(url, leads, sizeof url);
    }
    return FAIL(w, "GitHub's answers lead nowhere: try again later");
}

/* The checksum of `file` in a list as sha256sum writes it. */
static bool checksum(const char *list, const char *file, char sum[65])
{
    char line[1024], name[512];
    FILE *f = fopen(list, "re");
    bool found = false;
    while (f && !found && fgets(line, sizeof line, f))
        found = sscanf(line, "%64[0-9a-f] %511[^\r\n]", sum, name) == 2 && strlen(sum) == 64 && !strcmp(name + strspn(name, " *"), file);
    if (f) fclose(f);
    return found;
}

/* ---- files */

static int delete_one(const char *path, const struct stat *s, int kind, struct FTW *at)
{
    (void)s, (void)kind, (void)at;
    remove(path);
    return 0;
}

static bool delete_all(const char *path)
{
    struct stat s;
    nftw(path, delete_one, 16, FTW_DEPTH | FTW_PHYS);
    return lstat(path, &s) != 0;
}

/* Whether a link in a folder `depth` below the release's leads out of that. */
static bool leads_out(const char *link, int depth)
{
    if (*link == '/') return true;
    while (*link) {
        size_t length = strcspn(link, "/");
        if (length == 2 && !memcmp(link, "..", 2)) depth--;
        else if (length && !(length == 1 && *link == '.')) depth++;
        if (depth < 0) return true;
        link += length;
        link += strspn(link, "/");
    }
    return false;
}

/* What is in a folder is given to `look`, with its path from the top, until that is false. */
typedef struct Walk {
    const char *top, *other;    /* `other`: the release to compare with */
    const char *listed;         /* the files that came with this one, each between two line ends; or null */
    char found[PATH_MAX];
} Walk;
static bool walk(Walk *w, const char *inside, int depth, bool (*look)(Walk *, const char *, const struct stat *, int))
{
    char path[PATH_MAX];
    DIR *d = put(path, sizeof path, "%s/%s", w->top, inside) ? opendir(path) : NULL;
    bool good = d && depth < 64;
    if (!good) put(w->found, sizeof w->found, "%s", inside);
    for (struct dirent *e; good && (e = readdir(d));) {
        if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, "..")) continue;
        struct stat s;
        char one[PATH_MAX];
        good = put(one, sizeof one, "%s%s%s", inside, *inside ? "/" : "", e->d_name) && put(path, sizeof path, "%s/%s", w->top, one) && !lstat(path, &s) &&
            look(w, one, &s, depth);
        if (!good) put(w->found, sizeof w->found, "%s", one);
        else if (S_ISDIR(s.st_mode)) good = walk(w, one, depth + 1, look);
    }
    if (d) closedir(d);
    return good;
}

/* Of a new release: files, folders, and links that stay inside. */
static bool is_plain(Walk *w, const char *inside, const struct stat *s, int depth)
{
    if (S_ISREG(s->st_mode) || S_ISDIR(s->st_mode)) return !(s->st_mode & (S_ISUID | S_ISGID));
    if (!S_ISLNK(s->st_mode)) return false;
    char path[PATH_MAX], link[PATH_MAX];
    ssize_t length = put(path, sizeof path, "%s/%s", w->top, inside) ? readlink(path, link, sizeof link - 1) : -1;
    if (length < 0) return false;
    link[length] = 0;
    return !leads_out(link, depth);
}

/* Of the folder that is there: from a release. Either the new one has it too, or it is of an older one: all that is in a release
 * has the time 0, or is in its list. The rest is the player's, but for what Python makes of a script beside it. */
static bool is_ours(Walk *w, const char *inside, const struct stat *s, int depth)
{
    (void)depth;
    struct stat other;
    char path[PATH_MAX];
    if (S_ISDIR(s->st_mode) || s->st_mtime == 0) return true;
    if (put(path, sizeof path, "%s/%s", w->other, inside) && !lstat(path, &other) && !S_ISDIR(other.st_mode)) return true;
    const char *folder = strstr(inside, "__pycache__/");
    if (folder && (folder == inside || folder[-1] == '/') && !strchr(folder + strlen("__pycache__/"), '/') && ends_with(inside, ".pyc")) return true;
    return w->listed && put(path, sizeof path, "\n%s\n", inside) && strstr(w->listed, path);
}

/* A release's list, with a line end before it too; null if it has none. */
static char *read_list(const char *top, const char *list)
{
    char path[PATH_MAX], *all = NULL;
    struct stat s;
    FILE *f = put(path, sizeof path, "%s/%s", top, list) ? fopen(path, "re") : NULL;
    if (f && !fstat(fileno(f), &s) && S_ISREG(s.st_mode) && s.st_size < 16 << 20 && (all = malloc((size_t)s.st_size + 3))) {
        size_t length = fread(all + 1, 1, (size_t)s.st_size, f);
        all[0] = '\n';
        memcpy(all + 1 + length, "\n", 2);
    }
    if (f) fclose(f);
    return all;
}

/* ---- the program that is there */

/* Whether something runs from the folder. Its path is another one in a container of its own: then the file tells. */
static bool is_running(const Work *w, const char *program)
{
    struct stat own, s;
    bool found = false, known = !stat(program, &own);
    size_t length = strlen(w->folder);
    DIR *d = opendir("/proc");
    for (struct dirent *e; d && !found && (e = readdir(d));) {
        char path[300], exe[PATH_MAX], line[PATH_MAX + 16] = "";
        if (!isdigit((unsigned char)e->d_name[0]) || atoi(e->d_name) == getpid()) continue;
        snprintf(path, sizeof path, "/proc/%s/exe", e->d_name);
        ssize_t got = readlink(path, exe, sizeof exe - 1);
        exe[got > 0 ? got : 0] = 0;
        found = (!strncmp(exe, w->folder, length) && exe[length] == '/') || (known && !stat(path, &s) && s.st_dev == own.st_dev && s.st_ino == own.st_ino);
        if (!found) continue;
        /* (another update is no reason: the lock is for those) */
        snprintf(path, sizeof path, "/proc/%s/cmdline", e->d_name);
        int file = open(path, O_RDONLY | O_CLOEXEC);
        got = file < 0 ? 0 : read(file, line, sizeof line - 1);
        if (file >= 0) close(file);
        size_t first = strlen(line) + 1;
        if (got > 0 && first < (size_t)got && !strcmp(line + first, "update")) found = false;
    }
    if (d) closedir(d);
    return found;
}

/* Whose copy it is, if not the player's. Pogue unpacks CONSOLE/runtime in its folder, with installed.json beside it, and
 * runners/wine-pogue; wine-pogue its dosbox-x, with its release in .release. */
static const char *whose(const Work *w)
{
    char path[PATH_MAX];
    const char *base = strrchr(w->folder, '/') + 1;
    bool in_pogues = strstr(w->folder, "/pogue/");
    if (put(path, sizeof path, "%s/INSTALLED_TAG", w->folder) && !access(path, F_OK)) return "Pogue";
    if (put(path, sizeof path, "%s/.release", w->folder) && !access(path, F_OK)) return "wine-pogue";
    if (!strcmp(base, "runtime")) return in_pogues || (put(path, sizeof path, "%s/installed.json", w->parent) && !access(path, F_OK)) ? "Pogue" : NULL;
    return in_pogues && ends_with(w->parent, "/runners") ? "Pogue" : NULL;
}

static bool is_packaged(const char *folder)
{
    static const char *const systems[] = {"/usr/", "/bin/", "/app/", "/snap/", "/nix/", "/gnu/"};
    char path[PATH_MAX + 1];
    snprintf(path, sizeof path, "%s/", folder);
    for (size_t i = 0; i < sizeof systems / sizeof *systems; i++)
        if (!strncmp(path, systems[i], strlen(systems[i]))) return strncmp(path, "/usr/local/", 11) != 0;
    return false;
}

/* ---- the update */

/* .FOLDER.update, empty but for the lock, which only one has. */
static bool begin(Work *w)
{
    char path[PATH_MAX];
    if (!put(path, sizeof path, "%s/lock", w->beside)) return FAIL(w, "the path of %s is too long", w->folder);
    for (int i = 0; i < 20; i++) {
        struct stat s, locked;
        if (mkdir(w->beside, 0700) && errno != EEXIST) return FAIL(w, "%s can't be written to: %s", w->parent, strerror(errno));
        if (lstat(w->beside, &s)) continue;
        if (!S_ISDIR(s.st_mode) || s.st_uid != geteuid()) return FAIL(w, "%s is in the way: move it away first", w->beside);
        w->lock = open(path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0600);
        if (w->lock < 0 && errno == ENOENT) continue;
        if (w->lock < 0) return FAIL(w, "%s can't be written to: %s", w->beside, strerror(errno));
        if (flock(w->lock, LOCK_EX | LOCK_NB)) {
            int error = errno;
            close(w->lock);
            return error == EWOULDBLOCK ? FAIL(w, "another update is at work: let it finish first") : FAIL(w, "%s can't be locked: %s", path, strerror(error));
        }
        /* (the one before may have deleted it just now) */
        if (!fstat(w->lock, &locked) && !stat(path, &s) && s.st_dev == locked.st_dev && s.st_ino == locked.st_ino) {
            put(path, sizeof path, "%s/archive", w->beside);
            unlink(path);
            put(path, sizeof path, "%s/new", w->beside);
            return delete_all(path) || FAIL(w, "%s can't be deleted: delete it yourself", path);
        }
        close(w->lock);
    }
    return FAIL(w, "another update is at work: let it finish first");
}

/* The release in `new`, checked, and seen to run here. Where it is goes into `top`. */
static bool get(const Work *w, const PogueUpdate *u, const char *program, const char *tag, char *top)
{
    char url[URL], file[256], archive[PATH_MAX], new[PATH_MAX], sum[65], said[256];
    const char *sums = u->sums ? u->sums : "SHA256SUMS";
    if (!put(archive, sizeof archive, "%s/archive", w->beside) || !put(new, sizeof new, "%s/new", w->beside)) return false;
    put(file, sizeof file, "%s-" ARCH ".tar.xz", u->name);
    put(url, sizeof url, OWNER "%s/releases/download/%s/%s", u->name, tag, sums);
    if (!fetch(w, url, archive, 65536, false, NULL)) return false;
    if (!checksum(archive, file, sum)) return FAIL(w, "%s has no %s to download", tag, file);
    unlink(archive);

    say(w, "downloading %s", tag);
    put(url, sizeof url, OWNER "%s/releases/download/%s/%s", u->name, tag, file);
    if (!fetch(w, url, archive, LARGEST, isatty(2), NULL)) return false;
    if (RUN(WITH(.in = archive, .said = said, .size = sizeof said), "sha256sum") || strncmp(said, sum, 64) || said[64] != ' ')
        return told_to_stop ? false : FAIL(w, "the download is damaged, so nothing was changed: try again later");

    if (mkdir(new, 0755)) return FAIL(w, "%s can't be made: %s", new, strerror(errno));
    /* (tar itself keeps to the folder: paths and links that lead out are an error, or are made to stay inside.
     * --force-local: a colon in a path is no other computer) */
    if (RUN(WITH(.largest = 4 * (rlim_t)LARGEST), "tar", "--force-local", "--no-same-owner", "-C", new, "-xJf", archive))
        return told_to_stop ? false : FAIL(w, "%s can't be unpacked in %s, so nothing was changed: is the disk full?", tag, w->parent);
    unlink(archive);

    /* The program is at the top, or in the one folder there. */
    char path[PATH_MAX];
    struct stat s;
    put(top, PATH_MAX, "%s", new);
    if (put(path, sizeof path, "%s/%s", top, program) && lstat(path, &s)) {
        DIR *d = opendir(new);
        for (struct dirent *e; d && (e = readdir(d));)
            if (e->d_name[0] != '.' && !put(top, PATH_MAX, "%s/%s", new, e->d_name)) break;
        if (d) closedir(d);
    }
    Walk found = {.top = top};
    if (!put(path, sizeof path, "%s/%s", top, program) || lstat(path, &s) || !S_ISREG(s.st_mode)) return FAIL(w, "%s has no %s in it, so nothing was changed", tag, program);
    if (!walk(&found, "", 0, is_plain)) return FAIL(w, "%s has something in it that doesn't belong there, so nothing was changed: %s", tag, found.found);

    /* This also tells one for another processor, or for a newer system. */
    if (RUN(WITH(.said = said, .size = sizeof said, .quiet = true, .seconds = 60), path, (char *)(u->ask ? u->ask : "version")))
        return told_to_stop ? false : FAIL(w, "%s doesn't run on this computer, so nothing was changed", tag);
    bool right = false;
    for (char *rest = said, *word; !right && (word = strsep(&rest, " \r\n"));) right = !strcmp(word, tag);
    return right || FAIL(w, "what was downloaded isn't %s, so nothing was changed", tag);
}

/* The two folders change places. */
static bool swap(const Work *w, const char *new)
{
    struct stat s;
    int d = open(new, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    /* (all of it is on the disk first) */
    bool good = !stat(w->folder, &s) && !chmod(new, s.st_mode & 07777) && d >= 0 && !syncfs(d);
    if (d >= 0) close(d);
    if (good && syscall(SYS_renameat2, AT_FDCWD, new, AT_FDCWD, w->folder, RENAME_EXCHANGE)) {
        good = false;
        /* (some file systems, NFS among them, can't do it in one step) */
        char old[PATH_MAX];
        if ((errno == EINVAL || errno == ENOSYS) && put(old, sizeof old, "%s/old", w->beside) && !rename(w->folder, old)) {
            good = !rename(new, w->folder);
            int error = errno;
            if (!good && rename(old, w->folder)) return FAIL(w, "%s is in %s now: move it back", w->folder, old);
            errno = error;
        }
    }
    if (!good) return FAIL(w, "%s can't be replaced: %s", w->folder, strerror(errno));
    if ((d = open(w->parent, O_RDONLY | O_DIRECTORY | O_CLOEXEC)) >= 0) fsync(d), close(d);
    return true;
}

static bool replace(const Work *w, const PogueUpdate *u, const char *program, const char *tag)
{
    char new[PATH_MAX], own[PATH_MAX], here[PATH_MAX];
    if (!get(w, u, program, tag, new)) return false;
    char *listed = u->list ? read_list(w->folder, u->list) : NULL;
    Walk found = {.top = w->folder, .other = new, .listed = listed};
    bool ours = walk(&found, "", 0, is_ours);
    free(listed);
    if (!ours)
        return FAIL(w, "%s has something in it that didn't come with %s: %s. Nothing was changed. Move it out of there, then update again", w->folder, w->name, found.found);
    put(own, sizeof own, "%s/%s", w->folder, program);
    if (is_running(w, own)) return FAIL(w, "%s is running: close it first", w->name);
    size_t length = strlen(w->folder);
    bool inside = getcwd(here, sizeof here) && !strncmp(here, w->folder, length) && (!here[length] || here[length] == '/');

    sigset_t all, before;
    sigfillset(&all);
    sigprocmask(SIG_BLOCK, &all, &before);
    bool good = !told_to_stop && swap(w, new);
    sigprocmask(SIG_SETMASK, &before, NULL);
    if (!good) return false;
    say(w, "%s: %s is now %s", own, u->version, tag);
    if (inside) say(w, "a terminal that is in that folder has to go into it again first: cd .");
    return true;
}

int pogue_update(const PogueUpdate *u)
{
    Work w = {.name = u->name, .lock = -1};
    const char *program = u->program ? u->program : u->name;
    char own[PATH_MAX], file[PATH_MAX], tag[TAG];
    struct stat s;
    ssize_t length = readlink("/proc/self/exe", own, sizeof own - 1);
    own[length > 0 ? length : 0] = 0;
    if (own[0] != '/' || lstat(own, &s)) return say(&w, "it can't be told where this program is"), 1;
    put(file, sizeof file, "/%s", program);
    size_t top = strlen(own) - (ends_with(own, file) ? strlen(file) : 0);
    snprintf(w.folder, sizeof w.folder, "%.*s", (int)top, own);
    char *base = strrchr(w.folder, '/');
    if (top != strlen(own) && base) snprintf(w.parent, sizeof w.parent, "%.*s", base == w.folder ? 1 : (int)(base - w.folder), w.folder);
    if (is_packaged(own)) return say(&w, "this one came with the system's packages, which update it"), 1;
    if (!w.parent[0]) return say(&w, "%s isn't as it was in the release, where it is %s in a folder of its own", own, program), 1;
    const char *owner = whose(&w);
    if (owner) return say(&w, "this one belongs to %s, which updates it", owner), 1;
    if (!put(w.beside, sizeof w.beside, "%s/.%s.update", w.parent, base + 1)) return say(&w, "the path of %s is too long", own), 1;
    static const char *const tools[] = {"tar", "xz", "sha256sum"};
    if (!have("curl") && !have("wget")) return say(&w, "curl is missing: install it first"), 1;
    for (int i = 0; i < 3; i++)
        if (!have(tools[i])) return say(&w, "%s is missing: install it first", tools[i]), 1;

    struct sigaction on = {.sa_handler = stop};
    sigaction(SIGINT, &on, NULL), sigaction(SIGTERM, &on, NULL), sigaction(SIGHUP, &on, NULL);
    char latest[URL];
    put(latest, sizeof latest, OWNER "%s/releases/latest", u->name);
    bool good = fetch(&w, latest, "/dev/null", 1 << 20, false, tag);
    if (good && number(tag) <= number(u->version)) return say(&w, "%s is up to date (%s)", own, u->version), 0;
    if (good && !geteuid() && !stat(w.folder, &s) && s.st_uid) good = FAIL(&w, "%s isn't root's: update it without sudo", w.folder);
    if (good && (access(w.folder, W_OK) || access(w.parent, W_OK)))
        good = FAIL(&w, "%s is out, but %s can't be written to: %s", tag, access(w.folder, W_OK) ? w.folder : w.parent, strerror(errno));
    if (good && is_running(&w, own)) good = FAIL(&w, "%s is running: close it first", w.name);
    if (good && (good = begin(&w))) {
        good = replace(&w, u, program, tag);
        /* (after a swap in two steps that went wrong the old one is in there) */
        struct stat there;
        if (!lstat(w.folder, &there) && !delete_all(w.beside)) say(&w, "%s can't be deleted: delete it yourself", w.beside);
        close(w.lock);
    }
    if (!good && told_to_stop) say(&w, "stopped: nothing was changed");
    return !good;
}
