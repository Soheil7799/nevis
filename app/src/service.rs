//! One nevis per app id, kept ready: later launches' paths come in over the socket
//! (`instance.rs`) and open here (`tabs::outside`); `--service` (the systemd user unit,
//! `data/nevis.service.in`) keeps running with no window open, as GTK nevis's
//! `--gapplication-service`; SIGTERM, SIGINT and SIGHUP (`systemctl --user restart`, logging
//! out, Ctrl+C, the terminal closing) keep every tab first, as Ctrl+Q does, so a restart
//! brings them back.

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::OnceLock;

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

/// Blocks SIGTERM, SIGINT and SIGHUP in this thread and every thread started after it, so
/// `listen`'s thread takes them (`sigwait`) and nevis stops on its own loop. Call first in
/// `main`, before any thread starts. A program nevis starts inherits the mask, so it must clear
/// it before it runs (`theme::blink_monitor` does): std's `Command` keeps it.
pub fn hold_stop_signals() -> libc::sigset_t {
    // SAFETY: a zeroed sigset_t is valid storage; the calls only fill and apply it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGHUP);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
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

/// Takes later launches (on `listener`) and the stop signals held by `hold_stop_signals`.
pub fn listen(listener: Option<UnixListener>, signals: libc::sigset_t, service: bool, cx: &mut App) {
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
    std::thread::spawn(move || {
        // Every signal, not just the first: quitting may be held up by a question (the
        // session couldn't be written), and a later signal asks again.
        let mut signal = 0;
        // SAFETY: `signals` is the set `hold_stop_signals` blocked; sigwait only reads it.
        while unsafe { libc::sigwait(&signals, &mut signal) } == 0 {
            if tx.unbounded_send(Asked::Stop).is_err() {
                return;
            }
        }
        eprintln!("nevis: no longer waiting for stop signals");
    });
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
