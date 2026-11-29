//! `nevis [file… | folder]`: hands the paths to the running nevis-app over its
//! socket (`instance.rs`) without loading GPUI, so opening a file costs a few milliseconds;
//! with none running (or for options and timing runs) it becomes the full app, `nevis-app`.
//! (GTK nevis, up to 0.3.0, had a `nevis` launcher doing the same over D-Bus.)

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
                eprintln!("nevis: the running nevis didn't take it: {why}");
                std::process::exit(1);
            }
        }
    }
    let app = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("nevis-app")))
        .filter(|path| path.exists())
        .unwrap_or_else(|| "nevis-app".into());
    let error = Command::new(app).args(&args).exec();
    eprintln!("nevis: could not start nevis-app: {error}");
    std::process::exit(1);
}
