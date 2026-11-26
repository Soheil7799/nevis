//! `nevis-gpui-launch [file… | folder]`: hands the paths to the running nevis-gpui over its
//! socket (`instance.rs`) without loading GPUI, so opening a file costs a few milliseconds;
//! with none running (or for options and timing runs) it becomes the full app, `nevis-gpui`.
//! GTK nevis's `nevis` launcher does the same over D-Bus for the GTK app.

// The app's side (claim, serve) goes unused here.
#[allow(dead_code)]
#[path = "instance.rs"]
mod instance;

use std::os::unix::process::CommandExt;
use std::process::Command;

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let options = args.iter().any(|arg| arg.as_encoded_bytes().starts_with(b"-"));
    if !options && !instance::own_process() && let Some(socket) = instance::socket_path(&instance::app_id()) {
        match instance::hand_over(&socket, &instance::absolute(args.clone())) {
            Ok(()) => return,
            Err(instance::HandOverError::NotRunning) => {}
            Err(instance::HandOverError::Failed(why)) => {
                eprintln!("nevis-gpui-launch: the running nevis didn't take it: {why}");
                std::process::exit(1);
            }
        }
    }
    let app = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("nevis-gpui")))
        .filter(|path| path.exists())
        .unwrap_or_else(|| "nevis-gpui".into());
    let error = Command::new(app).args(&args).exec();
    eprintln!("nevis-gpui-launch: could not start nevis-gpui: {error}");
    std::process::exit(1);
}
