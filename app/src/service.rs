//! One nevis per app id, kept ready: later launches' paths come in over the socket
//! (`instance.rs`) and open here (`tabs::outside`); `--service` (the systemd user unit,
//! `data/nevis.service.in`) keeps running with no window open, as GTK nevis's
//! `--gapplication-service`; SIGTERM, SIGINT and SIGHUP (`systemctl --user restart`, logging
//! out, Ctrl+C, the terminal closing) keep every tab first, as Ctrl+Q does, so a restart
//! brings them back.

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::io::Read;
use std::os::fd::FromRawFd;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{App, AsyncApp, Global};
use nevis_core::session;

use crate::instance::{self, Claim, HandOverError};

/// Running as the service: no window open is no reason to quit.
struct Service;

impl Global for Service {}

pub fn is_service(cx: &App) -> bool {
    cx.has_global::<Service>()
}

enum Asked {
    Open(Vec<PathBuf>),
    Stop,
}

/// The pipe a stop signal writes a byte to (`on_stop_signal`); -1 before `catch_stop_signals`.
static STOP_PIPE: AtomicI32 = AtomicI32::new(-1);
/// nevis's pid: a child between fork and exec still has the handler and must not write.
static STOP_PID: AtomicI32 = AtomicI32::new(-1);
/// The signals that stop nevis, keeping every tab.
const STOP_SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

extern "C" fn on_stop_signal(_: libc::c_int) {
    // SAFETY: only getpid, write and errno, which are async-signal-safe. A full pipe drops the
    // byte: nevis is stopping already.
    unsafe {
        let errno = *libc::__errno_location();
        let fd = STOP_PIPE.load(Ordering::Relaxed);
        if fd >= 0 && libc::getpid() == STOP_PID.load(Ordering::Relaxed) {
            libc::write(fd, [1u8].as_ptr().cast(), 1);
        }
        *libc::__errno_location() = errno;
    }
}

/// Catches SIGTERM, SIGINT and SIGHUP from now on: each is a byte on the pipe this returns,
/// read by `listen`'s thread, so nevis stops on its own loop. None is blocked (even when nevis
/// was started with them blocked), so a program nevis starts (gsettings, xdg-open and what it
/// opens) gets them as usual: exec puts a caught signal back to its default. Call first in
/// `main`, before any thread starts. On an error nothing is left changed.
pub fn catch_stop_signals() -> std::io::Result<std::fs::File> {
    let mut fds = [0; 2];
    // SAFETY: plain calls on fds this function made and on zeroed sigaction/sigset_t values,
    // which are valid starts.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let undo = |err: std::io::Error, installed: &[libc::c_int]| {
            for &signal in installed {
                libc::signal(signal, libc::SIG_DFL);
            }
            STOP_PIPE.store(-1, Ordering::Relaxed);
            libc::close(fds[0]);
            libc::close(fds[1]);
            Err(err)
        };
        // Only the handler's end never blocks; the reading thread waits on the other.
        if libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK) != 0 {
            return undo(std::io::Error::last_os_error(), &[]);
        }
        STOP_PID.store(libc::getpid(), Ordering::Relaxed);
        STOP_PIPE.store(fds[1], Ordering::Relaxed);
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for (n, &signal) in STOP_SIGNALS.iter().enumerate() {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_stop_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return undo(std::io::Error::last_os_error(), &STOP_SIGNALS[..n]);
            }
            libc::sigaddset(&mut set, signal);
        }
        let failed = libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        if failed != 0 {
            return undo(std::io::Error::from_raw_os_error(failed), &STOP_SIGNALS);
        }
        Ok(std::fs::File::from_raw_fd(fds[0]))
    }
}

/// Puts the stop signals back to their defaults, for a test that caught them.
#[cfg(test)]
pub fn release_stop_signals() {
    STOP_PIPE.store(-1, Ordering::Relaxed);
    for signal in STOP_SIGNALS {
        // SAFETY: restores the default disposition.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
}

/// The lock on the session and drafts, held for the process's lifetime.
static SESSION_LOCK: OnceLock<std::fs::File> = OnceLock::new();

/// This process is the instance for the app id (`Some`: it listens there), or it hands
/// `paths` to the running one and exits. Timing runs, and a missing runtime folder, run alone.
/// Only one process keeps the session (`state_dir()/lock`), or two would let go of each
/// other's drafts: one that can't take it and can't hand over runs without a session.
pub fn claim(paths: &[PathBuf], service: bool) -> Option<UnixListener> {
    let locked = !session::enabled() || take_session_lock();
    let listener = claim_socket(paths, service, locked);
    if !locked {
        eprintln!(
            "nevis: another nevis keeps the session ({}): this one keeps none, and asks about unsaved changes when it quits",
            nevis_core::positions::state_dir().display()
        );
        session::disable();
    }
    listener
}

fn take_session_lock() -> bool {
    let path = nevis_core::positions::state_dir().join("lock");
    match instance::lock(&path) {
        Ok(Some(file)) => SESSION_LOCK.set(file).is_ok(),
        Ok(None) => false,
        Err(err) => {
            eprintln!("nevis: {}: {err}", path.display());
            false
        }
    }
}

fn claim_socket(paths: &[PathBuf], service: bool, locked: bool) -> Option<UnixListener> {
    if instance::own_process() {
        return None;
    }
    let socket = instance::socket_path(&instance::app_id())?;
    if !locked {
        // The socket isn't this one's to replace: the process with the lock may be about to
        // listen there. It is handed the paths if it answers; else this one runs alone.
        if service {
            eprintln!("nevis: already running (the session is locked)");
            std::process::exit(0)
        }
        return match instance::hand_over(&socket, paths) {
            Ok(()) => std::process::exit(0),
            Err(HandOverError::NotRunning) => None,
            Err(HandOverError::Failed(why)) => {
                eprintln!("nevis: the running nevis didn't take it: {why}");
                std::process::exit(1)
            }
        };
    }
    match instance::claim(&socket) {
        Ok(Claim::Mine(listener)) => Some(listener),
        // The service started while nevis runs: that one serves.
        Ok(Claim::Running) if service => {
            eprintln!("nevis: already running ({})", socket.display());
            std::process::exit(0)
        }
        Ok(Claim::Running) => match instance::hand_over(&socket, paths) {
            Ok(()) => std::process::exit(0),
            // It quit in between: this one runs, alone.
            Err(HandOverError::NotRunning) => None,
            Err(HandOverError::Failed(why)) => {
                eprintln!("nevis: the running nevis didn't take it: {why}");
                std::process::exit(1)
            }
        },
        Err(err) => {
            eprintln!("nevis: running alone ({}): {err}", socket.display());
            None
        }
    }
}

/// Takes later launches (on `listener`) and the stop signals `catch_stop_signals` caught.
pub fn listen(listener: Option<UnixListener>, signals: Option<std::fs::File>, service: bool, cx: &mut App) {
    if service {
        cx.set_global(Service);
        // GPUI's own default on Linux quits with the last window.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
    }
    let (tx, mut rx) = mpsc::unbounded();
    if let Some(listener) = listener {
        let tx = tx.clone();
        std::thread::spawn(move || {
            // One at a time, each bounded in size and time (`instance::serve`).
            for stream in listener.incoming().flatten() {
                if let Some(paths) = instance::serve(stream)
                    && tx.unbounded_send(Asked::Open(paths)).is_err()
                {
                    return;
                }
            }
        });
    }
    if let Some(mut signals) = signals {
        std::thread::spawn(move || {
            // Every signal, not just the first: quitting may be held up by a question (the
            // session couldn't be written), and a later signal asks again.
            let mut byte = [0u8];
            while signals.read_exact(&mut byte).is_ok() {
                if tx.unbounded_send(Asked::Stop).is_err() {
                    return;
                }
            }
            eprintln!("nevis: no longer waiting for stop signals");
        });
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(asked) = rx.next().await {
            cx.update(|cx| match asked {
                Asked::Open(paths) => crate::tabs::outside::open(paths, cx),
                Asked::Stop => stop(cx),
            });
        }
    })
    .detach();
}

/// Everything kept, then nevis quits. With no window open the session on disk is already
/// how nevis was left: writing it now would empty it.
fn stop(cx: &mut App) {
    if cx.windows().is_empty() {
        cx.quit();
    } else {
        crate::tabs::quit(cx);
    }
}
