//! Shuts the player's process in, before it reads a byte of a game. What it can still do: read the game's own folder and the
//! parts of the system that a graphics driver is made of, use the graphics card, and talk to the window's process over the
//! socket it was given. It can't open a connection, start a program, or write, make or remove a file anywhere.
//!
//! Three layers that don't depend on each other: namespaces of its own (a network with nothing in it), where the system lets
//! a program have them; Landlock, for files, devices and what other processes can be reached; and seccomp, for the kernel's
//! calls. The last two are required: without them nothing is run.

use std::ffi::CString;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};

pub struct Rules {
    /// Read only
    pub read: Vec<PathBuf>,
    /// The graphics card's devices, and what its driver reads
    pub graphics: bool,
    /// Bytes of memory of its own
    pub memory: u64,
    /// Seconds of the processor's time, or 0
    pub seconds: u64,
}

fn check(result: libc::c_long) -> Result<libc::c_long> {
    if result < 0 { Err(Error::last_os_error()) } else { Ok(result) }
}

/// To be called with one thread only. Says how it went, for the log.
pub fn confine(rules: &Rules) -> Result<String> {
    limits(rules);
    let namespaces = namespaces();
    unsafe { check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0).into())? };
    let landlock = landlock(rules)?;
    seccomp()?;
    let namespaces = match namespaces {
        Ok(()) => "namespaces of its own".to_string(),
        Err(error) => format!("no namespaces of its own ({error})"),
    };
    Ok(format!("Landlock {landlock}, seccomp, {namespaces}"))
}

fn limits(rules: &Rules) {
    let set = |what, most: u64| {
        let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
        unsafe { libc::setrlimit(what, &limit) };
    };
    set(libc::RLIMIT_CORE, 0);
    set(libc::RLIMIT_NOFILE, 1024);
    set(libc::RLIMIT_DATA, rules.memory);
    if rules.seconds > 0 {
        set(libc::RLIMIT_CPU, rules.seconds);
    }
    // Should memory run out all the same, it goes first
    let _ = std::fs::write("/proc/self/oom_score_adj", "900");
}

fn namespaces() -> Result<()> {
    unsafe {
        let (user, group) = (libc::getuid(), libc::getgid());
        check(libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWIPC | libc::CLONE_NEWUTS).into())?;
        let _ = std::fs::write("/proc/self/setgroups", "deny");
        let _ = std::fs::write("/proc/self/uid_map", format!("{user} {user} 1"));
        let _ = std::fs::write("/proc/self/gid_map", format!("{group} {group} 1"));
        // It has every power in there now, over nothing of worth. They are given up again
        #[repr(C)]
        struct Header(u32, i32);
        let none = [0u32; 6];
        check(libc::syscall(libc::SYS_capset, &Header(0x2008_0522, 0), none.as_ptr()))?;
    }
    Ok(())
}

// ---- Landlock: linux/landlock.h

const EXECUTE: u64 = 1 << 0;
const READ_FILE: u64 = 1 << 2;
const WRITE_FILE: u64 = 1 << 1;
const READ_DIR: u64 = 1 << 3;
const IOCTL_DEV: u64 = 1 << 15;

#[repr(C)]
struct Ruleset {
    files: u64,
    network: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathRule {
    allowed: u64,
    parent: i32,
}

fn landlock(rules: &Rules) -> Result<String> {
    unsafe {
        let version = check(libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u8>(), 0usize, 1u32))?;
        // Everything the kernel knows how to refuse is refused, but for what is allowed below
        let files = match version {
            1 => (1u64 << 13) - 1,
            2 => (1 << 14) - 1,
            3 | 4 => (1 << 15) - 1,
            _ => (1 << 16) - 1,
        };
        let _ = EXECUTE;
        let ruleset = Ruleset { files, network: if version >= 4 { 3 } else { 0 }, scoped: if version >= 6 { 3 } else { 0 } };
        let size = if version >= 6 { 24 } else if version >= 4 { 16 } else { 8usize };
        let fd = check(libc::syscall(libc::SYS_landlock_create_ruleset, &ruleset, size, 0u32))? as i32;
        let allow = |path: &Path, access: u64| -> Result<()> {
            let name = CString::new(path.as_os_str().as_encoded_bytes())?;
            let at = libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if at < 0 {
                return Err(Error::last_os_error());
            }
            let mut stat: libc::stat = std::mem::zeroed();
            libc::fstat(at, &mut stat);
            let folder = stat.st_mode & libc::S_IFMT == libc::S_IFDIR;
            let allowed = access & files & if folder { !0 } else { !READ_DIR };
            let result = check(libc::syscall(libc::SYS_landlock_add_rule, fd, 1u32, &PathRule { allowed, parent: at }, 0u32));
            libc::close(at);
            result.map(|_| ())
        };
        for path in &rules.read {
            allow(path, READ_FILE | READ_DIR)?;
        }
        if rules.graphics {
            for path in driver_files() {
                let _ = allow(&path, READ_FILE | READ_DIR);
            }
            for path in devices() {
                let _ = allow(&path, READ_FILE | READ_DIR | WRITE_FILE | IOCTL_DEV);
            }
        }
        let result = check(libc::syscall(libc::SYS_landlock_restrict_self, fd, 0u32));
        libc::close(fd);
        result?;
        Ok(version.to_string())
    }
}

/// What graphics drivers read: libraries, their lists of drivers, fonts, and what the kernel says of the hardware.
fn driver_files() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = [
        "/usr", "/lib", "/lib64", "/lib32", "/nix/store", "/run/opengl-driver", "/run/current-system/sw", "/etc/ld.so.cache",
        "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/vulkan", "/etc/glvnd", "/etc/egl", "/etc/drirc", "/etc/nvidia", "/etc/fonts", "/etc/localtime",
        "/etc/alternatives", "/sys/dev", "/sys/devices", "/sys/class/drm", "/sys/bus/pci", "/sys/module/nvidia", "/proc/self", "/proc/driver/nvidia",
        "/proc/cpuinfo", "/proc/meminfo", "/proc/modules", "/proc/devices", "/proc/sys/vm", "/proc/sys/kernel",
    ]
    .map(PathBuf::from)
    .into();
    // Drivers that the computer's owner names, as Flatpak and some desktops do
    for name in ["LD_LIBRARY_PATH", "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "__EGL_VENDOR_LIBRARY_FILENAMES", "__EGL_VENDOR_LIBRARY_DIRS", "LIBGL_DRIVERS_PATH", "GBM_BACKENDS_PATH"] {
        if let Some(value) = std::env::var_os(name) {
            all.extend(std::env::split_paths(&value).filter(|p| p.is_absolute() && !too_wide(p)));
        }
    }
    all
}

fn devices() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = ["/dev/dri", "/dev/null", "/dev/zero", "/dev/urandom", "/dev/random", "/dev/kgsl-3d0", "/dev/mali0"].map(PathBuf::from).into();
    if let Ok(folder) = std::fs::read_dir("/dev") {
        all.extend(folder.flatten().map(|e| e.path()).filter(|p| p.as_os_str().as_encoded_bytes().starts_with(b"/dev/nvidia")));
    }
    all
}

/// Whether a folder has far more in it than a game: the player's home, or one that is over it.
pub fn too_wide(folder: &Path) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from).and_then(|h| h.canonicalize().ok());
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    folder.components().count() < 3 || home.is_some_and(|home| home.starts_with(&folder))
}

// ---- seccomp

#[cfg(target_arch = "x86_64")]
const ARCHITECTURE: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const ARCHITECTURE: u32 = 0xC000_00B7;

/// Calls that a player, its threads and a graphics driver make. All others don't exist for it.
const ALLOWED: &[libc::c_long] = &[
    // files: only what Landlock lets it open
    libc::SYS_read, libc::SYS_write, libc::SYS_readv, libc::SYS_writev, libc::SYS_pread64, libc::SYS_pwrite64, libc::SYS_preadv,
    libc::SYS_pwritev, libc::SYS_close, libc::SYS_close_range, libc::SYS_fstat, libc::SYS_newfstatat, libc::SYS_statx, libc::SYS_openat,
    libc::SYS_openat2, libc::SYS_faccessat, libc::SYS_faccessat2, libc::SYS_readlinkat, libc::SYS_getdents64, libc::SYS_lseek, libc::SYS_getcwd,
    libc::SYS_statfs, libc::SYS_fstatfs, libc::SYS_dup, libc::SYS_dup3, libc::SYS_fcntl, libc::SYS_flock, libc::SYS_fadvise64,
    // memory
    libc::SYS_mmap, libc::SYS_munmap, libc::SYS_mprotect, libc::SYS_mremap, libc::SYS_madvise, libc::SYS_msync, libc::SYS_mincore,
    libc::SYS_mlock, libc::SYS_mlock2, libc::SYS_munlock, libc::SYS_brk, libc::SYS_memfd_create, libc::SYS_ftruncate, libc::SYS_fallocate,
    libc::SYS_membarrier, libc::SYS_get_mempolicy, libc::SYS_mbind,
    // threads and time
    libc::SYS_futex, libc::SYS_futex_waitv, libc::SYS_sched_yield, libc::SYS_sched_getaffinity, libc::SYS_sched_setaffinity,
    libc::SYS_sched_getparam, libc::SYS_sched_getscheduler, libc::SYS_sched_get_priority_max, libc::SYS_sched_get_priority_min,
    libc::SYS_getpriority, libc::SYS_setpriority, libc::SYS_nanosleep, libc::SYS_clock_nanosleep, libc::SYS_clock_gettime,
    libc::SYS_clock_getres, libc::SYS_gettimeofday, libc::SYS_set_robust_list, libc::SYS_get_robust_list, libc::SYS_rseq,
    libc::SYS_set_tid_address, libc::SYS_exit, libc::SYS_exit_group, libc::SYS_restart_syscall, libc::SYS_getcpu, libc::SYS_times,
    // signals, to itself
    libc::SYS_rt_sigaction, libc::SYS_rt_sigprocmask, libc::SYS_rt_sigreturn, libc::SYS_rt_sigtimedwait, libc::SYS_rt_sigpending, libc::SYS_sigaltstack,
    // what it is
    libc::SYS_getpid, libc::SYS_gettid, libc::SYS_getppid, libc::SYS_getuid, libc::SYS_geteuid, libc::SYS_getgid, libc::SYS_getegid,
    libc::SYS_getresuid, libc::SYS_getresgid, libc::SYS_getgroups, libc::SYS_getrusage, libc::SYS_getrandom, libc::SYS_uname, libc::SYS_sysinfo,
    // waiting, and the socket it was given: there is no way to another
    libc::SYS_ppoll, libc::SYS_pselect6, libc::SYS_epoll_create1, libc::SYS_epoll_ctl, libc::SYS_epoll_pwait, libc::SYS_eventfd2,
    libc::SYS_timerfd_create, libc::SYS_timerfd_settime, libc::SYS_timerfd_gettime, libc::SYS_pipe2, libc::SYS_sendto, libc::SYS_recvfrom,
    libc::SYS_sendmsg, libc::SYS_recvmsg,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_open,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_stat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_lstat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_access,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_readlink,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_poll,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_select,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_epoll_wait,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_epoll_create,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_pipe,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_dup2,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_time,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_arch_prctl,
];

/// Calls that a driver may try, and takes a no for better than that they don't exist
const REFUSED: &[libc::c_long] = &[
    libc::SYS_socket, libc::SYS_socketpair, libc::SYS_connect, libc::SYS_bind, libc::SYS_execve, libc::SYS_execveat, libc::SYS_mkdirat,
    libc::SYS_unlinkat, libc::SYS_renameat2, libc::SYS_ptrace, libc::SYS_kill, libc::SYS_tkill, libc::SYS_sched_setscheduler, libc::SYS_sched_setattr,
    libc::SYS_setrlimit, libc::SYS_unshare, libc::SYS_mount,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_mkdir,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_unlink,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_rename,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_rmdir,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_fork,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_vfork,
];

const LOAD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const EQUAL: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const AT_LEAST: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
const ANY_OF: u16 = 0x45; // BPF_JMP | BPF_JSET | BPF_K
const RETURN: u16 = 0x06;
const ALLOW: u32 = 0x7FFF_0000;
const KILL: u32 = 0x8000_0000;
const NO: u32 = 0x0005_0000 | libc::EPERM as u32;
const UNKNOWN: u32 = 0x0005_0000 | libc::ENOSYS as u32;

const fn op(code: u16, k: u32, yes: u8, no: u8) -> libc::sock_filter {
    libc::sock_filter { code, jt: yes, jf: no, k }
}

/// The low and high halves of a call's argument, both processors being little endian
const fn argument(index: u32) -> u32 {
    16 + index * 8
}

fn filter(own: u32) -> Vec<libc::sock_filter> {
    let mut f = vec![
        op(LOAD, 4, 0, 0),
        op(EQUAL, ARCHITECTURE, 1, 0),
        op(RETURN, KILL, 0, 0),
        op(LOAD, 0, 0, 0),
        // x86-64's second set of numbers, for programs of 32 bits
        op(AT_LEAST, 0x4000_0000, 0, 1),
        op(RETURN, UNKNOWN, 0, 0),
    ];
    for call in ALLOWED {
        f.push(op(EQUAL, *call as u32, 0, 1));
        f.push(op(RETURN, ALLOW, 0, 0));
    }
    // A new thread, but no new process, nor one with namespaces. The C library asks with clone3 first, whose flags can't be
    // seen from here, and goes on to this when there is none
    const THREAD: u32 = (libc::CLONE_VM | libc::CLONE_THREAD | libc::CLONE_SIGHAND) as u32;
    const SPACES: u32 = (libc::CLONE_NEWNS | libc::CLONE_NEWCGROUP | libc::CLONE_NEWUTS | libc::CLONE_NEWIPC | libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::CLONE_NEWNET) as u32;
    f.extend([
        op(EQUAL, libc::SYS_clone as u32, 0, 7),
        op(LOAD, argument(0), 0, 0),
        op(ANY_OF, SPACES, 4, 0),
        op(ANY_OF, THREAD & libc::CLONE_VM as u32, 0, 3),
        op(ANY_OF, THREAD & libc::CLONE_THREAD as u32, 0, 2),
        op(ANY_OF, THREAD & libc::CLONE_SIGHAND as u32, 0, 1),
        op(RETURN, ALLOW, 0, 0),
        op(RETURN, NO, 0, 0),
    ]);
    // A signal to a thread of its own: how a program that fails ends itself
    f.extend([
        op(EQUAL, libc::SYS_tgkill as u32, 0, 4),
        op(LOAD, argument(0), 0, 0),
        op(EQUAL, own, 0, 1),
        op(RETURN, ALLOW, 0, 0),
        op(RETURN, NO, 0, 0),
    ]);
    // Reading its limits, not setting them: there are no new ones, a null pointer
    f.extend([
        op(EQUAL, libc::SYS_prlimit64 as u32, 0, 6),
        op(LOAD, argument(2), 0, 0),
        op(EQUAL, 0, 0, 3),
        op(LOAD, argument(2) + 4, 0, 0),
        op(EQUAL, 0, 0, 1),
        op(RETURN, ALLOW, 0, 0),
        op(RETURN, NO, 0, 0),
    ]);
    // Names for threads and for memory
    f.extend([
        op(EQUAL, libc::SYS_prctl as u32, 0, 6),
        op(LOAD, argument(0), 0, 0),
        op(EQUAL, libc::PR_SET_NAME as u32, 2, 0),
        op(EQUAL, libc::PR_GET_NAME as u32, 1, 0),
        op(EQUAL, 0x5356_4D41 /* PR_SET_VMA */, 0, 1),
        op(RETURN, ALLOW, 0, 0),
        op(RETURN, NO, 0, 0),
    ]);
    // The card's own calls, but none that type into a terminal
    f.extend([
        op(EQUAL, libc::SYS_ioctl as u32, 0, 5),
        op(LOAD, argument(1), 0, 0),
        op(EQUAL, libc::TIOCSTI as u32, 2, 0),
        op(EQUAL, 0x541C /* TIOCLINUX */, 1, 0),
        op(RETURN, ALLOW, 0, 0),
        op(RETURN, NO, 0, 0),
    ]);
    for call in REFUSED {
        f.push(op(EQUAL, *call as u32, 0, 1));
        f.push(op(RETURN, NO, 0, 0));
    }
    f.push(op(RETURN, UNKNOWN, 0, 0));
    f
}

fn seccomp() -> Result<()> {
    unsafe {
        let mut filter = filter(libc::getpid() as u32);
        let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };
        // for all threads, should there be others already
        check(libc::syscall(libc::SYS_seccomp, 1u32, 1u32, &program))?;
    }
    Ok(())
}
