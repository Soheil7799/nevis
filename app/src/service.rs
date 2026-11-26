//! One nevis-gpui per app id, kept ready: later launches' paths come in over the socket
//! (`instance.rs`) and open here (`tabs::outside`); `--service` (the systemd user unit,
//! `data/nevis-gpui.service.in`) keeps running with no window open, as GTK nevis's
//! `--gapplication-service`; SIGTERM and SIGINT (`systemctl --user restart`, logging out,
//! Ctrl+C) keep every tab first, as Ctrl+Q does, so a restart brings them back.

use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{App, AsyncApp, Global};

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

/// Blocks SIGTERM and SIGINT in this thread and every thread started after it, so `listen`'s
/// thread takes them (`sigwait`) and nevis stops on its own loop. Call first in `main`, before
/// any thread starts. (Programs nevis starts get a clear mask: std's `Command` resets it.)
pub fn hold_stop_signals() -> libc::sigset_t {
    // SAFETY: a zeroed sigset_t is valid storage; the calls only fill and apply it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

/// This process is the instance for the app id (`Some`: it listens there), or it hands
/// `paths` to the running one and exits. Timing runs, and a missing runtime folder, run alone.
pub fn claim(paths: &[PathBuf], service: bool) -> Option<UnixListener> {
    if instance::own_process() {
        return None;
    }
    let socket = instance::socket_path(&instance::app_id())?;
    match instance::claim(&socket) {
        Ok(Claim::Mine(listener)) => Some(listener),
        // The service started while nevis runs: that one serves.
        Ok(Claim::Running) if service => {
            eprintln!("nevis-gpui: already running ({})", socket.display());
            std::process::exit(0)
        }
        Ok(Claim::Running) => match instance::hand_over(&socket, paths) {
            Ok(()) => std::process::exit(0),
            // It quit in between: this one runs, alone.
            Err(HandOverError::NotRunning) => None,
            Err(HandOverError::Failed(why)) => {
                eprintln!("nevis-gpui: the running nevis didn't take it: {why}");
                std::process::exit(1)
            }
        },
        Err(err) => {
            eprintln!("nevis-gpui: running alone ({}): {err}", socket.display());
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
        let mut signal = 0;
        // SAFETY: `signals` is the set `hold_stop_signals` blocked; sigwait only reads it.
        if unsafe { libc::sigwait(&signals, &mut signal) } == 0 {
            let _ = tx.unbounded_send(Asked::Stop);
        }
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
