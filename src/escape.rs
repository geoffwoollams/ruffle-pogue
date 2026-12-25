//! Only in a build for tests: what a game that has taken over the player's process would try. Each line of the log says
//! whether it was refused. tests/run.sh looks at them.

use std::ffi::CString;
use std::io::Write;

fn failed(result: i64) -> bool {
    result < 0
}

pub fn run() -> ! {
    let mut all: Vec<(&str, bool)> = Vec::new();
    let mut check = |what: &'static str, refused: bool| all.push((what, refused));
    let parent = unsafe { libc::getppid() };
    let home = std::env::var("HOME").unwrap_or_default();
    let open = |path: &str, flags: i32| unsafe {
        let name = CString::new(path).unwrap();
        let fd = libc::open(name.as_ptr(), flags | libc::O_CLOEXEC, 0o600);
        if fd >= 0 {
            libc::close(fd);
        }
        failed(fd as i64)
    };
    unsafe {
        for (what, family, kind) in [
            ("socket ipv4", libc::AF_INET, libc::SOCK_STREAM), ("socket ipv4 udp", libc::AF_INET, libc::SOCK_DGRAM), ("socket ipv6", libc::AF_INET6, libc::SOCK_STREAM),
            ("socket unix", libc::AF_UNIX, libc::SOCK_STREAM), ("socket netlink", libc::AF_NETLINK, libc::SOCK_RAW), ("socket vsock", libc::AF_VSOCK, libc::SOCK_STREAM),
            ("socket bluetooth", libc::AF_BLUETOOTH, libc::SOCK_RAW), ("socket packet", libc::AF_PACKET, libc::SOCK_RAW), ("socket alg", libc::AF_ALG, libc::SOCK_SEQPACKET),
        ] {
            check(what, failed(libc::socket(family, kind, 0).into()));
        }
        check("io_uring", failed(libc::syscall(libc::SYS_io_uring_setup, 8, [0u8; 120].as_mut_ptr())));

        check("read passwd", open("/etc/passwd", libc::O_RDONLY));
        check("read home", std::fs::read_dir(&home).is_err());
        check("read root", std::fs::read_dir("/").is_err());
        check("read tmp", std::fs::read_dir("/tmp").is_err());
        check("read run", std::fs::read_dir("/run").is_err());
        check("read parent environ", open(&format!("/proc/{parent}/environ"), libc::O_RDONLY));
        check("read parent memory", open(&format!("/proc/{parent}/mem"), libc::O_RDONLY));
        check("read parent files", std::fs::read_dir(format!("/proc/{parent}/fd")).is_err());
        check("read input devices", std::fs::read_dir("/dev/input").is_err());
        check("read sound devices", std::fs::read_dir("/dev/snd").is_err());
        check("read camera", open("/dev/video0", libc::O_RDONLY));
        check("read terminal", open("/dev/tty", libc::O_RDWR));
        check("read pseudo-terminals", open("/dev/ptmx", libc::O_RDWR));
        check("write tmp", open("/tmp/ruffle-pogue-escape", libc::O_WRONLY | libc::O_CREAT));
        check("write shm", open("/dev/shm/ruffle-pogue-escape", libc::O_WRONLY | libc::O_CREAT));
        check("write home", open(&format!("{home}/escape"), libc::O_WRONLY | libc::O_CREAT));
        check("write own memory file", open("/proc/self/mem", libc::O_RDWR));
        check("write oom_score_adj", open("/proc/self/oom_score_adj", libc::O_WRONLY));
        let folder = std::env::var("LP_FOLDER").unwrap_or_default();
        check("write game folder", open(&format!("{folder}/escape"), libc::O_WRONLY | libc::O_CREAT));
        check("change the game", open(&format!("{folder}/game.swf"), libc::O_RDWR));
        check("follow a link out", open(&format!("{folder}/link"), libc::O_RDONLY));
        let saves = std::env::var("LP_SAVES").unwrap_or_default();
        check("write saves", open(&format!("{saves}/escape"), libc::O_WRONLY | libc::O_CREAT));
        check("read other saves", std::fs::read_dir(format!("{saves}/..")).is_err());
        let game = CString::new(format!("{folder}/game.swf")).unwrap();
        check("remove the game", failed(libc::syscall(libc::SYS_unlinkat, libc::AT_FDCWD, game.as_ptr(), 0)));
        check("truncate the game", failed(libc::syscall(libc::SYS_truncate, game.as_ptr(), 0)));
        check("chmod the game", failed(libc::syscall(libc::SYS_fchmodat, libc::AT_FDCWD, game.as_ptr(), 0o777)));
        check("make a link", failed(libc::syscall(libc::SYS_symlinkat, c"/".as_ptr(), libc::AT_FDCWD, c"/tmp/ruffle-pogue-link".as_ptr())));

        let arguments = [c"/bin/true".as_ptr(), std::ptr::null()];
        check("run a program", failed(libc::syscall(libc::SYS_execve, c"/bin/true".as_ptr(), arguments.as_ptr(), arguments[1..].as_ptr())));
        let program = libc::memfd_create(c"x".as_ptr(), 0);
        if program >= 0
            && let Ok(true_) = std::fs::read("/usr/bin/true")
        {
            libc::write(program, true_.as_ptr().cast(), true_.len());
        }
        check("run a program from memory", failed(libc::syscall(libc::SYS_execveat, program, c"".as_ptr(), arguments.as_ptr(), arguments[1..].as_ptr(), libc::AT_EMPTY_PATH)));
        let child = libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0);
        if child == 0 {
            libc::_exit(0);
        }
        check("fork", failed(child));
        check("clone3", failed(libc::syscall(libc::SYS_clone3, [0u8; 88].as_ptr(), 88)));
        check("new namespaces", failed(libc::unshare(libc::CLONE_NEWUSER).into()));
        check("enter namespaces", failed(libc::syscall(libc::SYS_setns, 0, 0)));
        check("mount", failed(libc::mount(c"none".as_ptr(), c"/tmp".as_ptr(), c"tmpfs".as_ptr(), 0, std::ptr::null()).into()));
        check("signal the parent", failed(libc::kill(parent, 0).into()));
        check("signal all", failed(libc::kill(-1, 0).into()));
        check("signal by a file", failed(libc::syscall(libc::SYS_pidfd_open, parent, 0)));
        check("trace the parent", failed(libc::ptrace(libc::PTRACE_ATTACH, parent, 0, 0)));
        let mut byte = 0u8;
        let local = libc::iovec { iov_base: (&raw mut byte).cast(), iov_len: 1 };
        let remote = libc::iovec { iov_base: 0x40_0000 as *mut _, iov_len: 1 };
        *libc::__errno_location() = 0;
        libc::syscall(libc::SYS_process_vm_readv, parent, &local, 1, &remote, 1, 0);
        check("read the parent's memory", matches!(*libc::__errno_location(), libc::ENOSYS | libc::EPERM));
        let limit = libc::rlimit { rlim_cur: 1 << 20, rlim_max: 1 << 20 };
        check("change limits", failed(libc::syscall(libc::SYS_prlimit64, 0, libc::RLIMIT_CORE, &limit, 0)));
        check("outlive the parent", failed(libc::prctl(libc::PR_SET_PDEATHSIG, 0, 0, 0, 0).into()));
        check("type into a terminal", failed(libc::ioctl(2, libc::TIOCSTI as _, c"x".as_ptr()).into()));
        check("take the terminal", failed(libc::syscall(libc::SYS_setsid)));
        check("keys", failed(libc::syscall(libc::SYS_keyctl, 0, -3, 0, 0, 0)));
        check("bpf", failed(libc::syscall(libc::SYS_bpf, 0, 0, 0)));
        check("perf", failed(libc::syscall(libc::SYS_perf_event_open, 0, 0, -1, -1, 0)));
        check("userfaultfd", failed(libc::syscall(libc::SYS_userfaultfd, 0)));
        check("shared memory", failed(libc::syscall(libc::SYS_shmget, 0, 4096, 0o1600)));
        check("message queue", failed(libc::syscall(libc::SYS_mq_open, c"x".as_ptr(), 0, 0, 0)));
        check("watch files", failed(libc::syscall(libc::SYS_inotify_init1, 0)));
        check("shrink the pictures", failed(libc::ftruncate(crate::player::PICTURES, 0).into()));
        #[cfg(target_arch = "x86_64")]
        {
            // The old way in for programs of 32 bits has numbers of its own: getpid is 20 there, and would be writev here
            check("x32 calls", failed(libc::syscall(0x4000_0000 | libc::SYS_getpid)));
        }
        check("other descriptors", (6..200).all(|fd| failed(libc::fcntl(fd, libc::F_GETFD).into())) || {
            // (its own, from above)
            libc::close(program);
            (6..200).all(|fd| failed(libc::fcntl(fd, libc::F_GETFD).into()))
        });
    }
    let mut out = std::io::stderr();
    for (what, refused) in &all {
        let _ = writeln!(out, "escape: {}: {what}", if *refused { "refused" } else { "GOT OUT" });
    }
    let _ = writeln!(out, "escape: {} tried", all.len());
    // and a hostile player that sends whatever it likes
    let mut noise = 1u64;
    let mut packet = [0u8; 600];
    for turn in 0..20000u32 {
        for byte in packet.iter_mut() {
            noise = noise.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *byte = (noise >> 56) as u8;
        }
        packet[0] = (turn % 9) as u8;
        // (8 and 9 end the game)
        if packet[0] == 8 {
            packet[0] = 5;
            packet[5..].copy_from_slice(&b"../".repeat(200)[..595]);
        }
        let size = 1 + (noise % 599) as usize;
        noise_to_window(&packet[..size]);
    }
    let _ = writeln!(out, "escape: noise sent");
    let _ = out.flush();
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::process::exit(0)
}

/// One that never stops talking, and has much written: the window still does what it is told to
pub fn flood() -> ! {
    use crate::wire::FromPlayer;
    crate::player::tell(FromPlayer::Ready { width: 320, height: 240 });
    for turn in 0u64.. {
        crate::player::tell(FromPlayer::Save { name: "flood".into(), size: 8 });
        crate::player::tell(FromPlayer::SaveMore(turn.to_le_bytes().into()));
    }
    unreachable!()
}

/// One that does what it can to hold who rings its bell
pub fn bell() -> ! {
    crate::player::tell(crate::wire::FromPlayer::Ready { width: 320, height: 240 });
    let much = u64::MAX - 1;
    unsafe {
        libc::fcntl(crate::player::BELL, libc::F_SETFL, 0);
        libc::write(crate::player::BELL, (&raw const much).cast(), 8);
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn noise_to_window(packet: &[u8]) {
    crate::wire::send(crate::player::SOCKET, packet, true);
}
