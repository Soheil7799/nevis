//! One nevis-gpui per app id. The first one listens on a socket in the user's runtime folder
//! (`$XDG_RUNTIME_DIR/nevis/<app id>.sock`, the folder 0700, so only the user's processes
//! reach it); a later launch hands it the paths it was given and exits. Used by the app
//! (`main.rs`) and by the launcher (`launch.rs`), which loads nothing else: std and libc only.
//!
//! The protocol, one request per connection: the sender writes `nevis-open 1\n`, then absolute
//! paths, each ended by a NUL byte (none: "show nevis"), then shuts its side; the app answers `ok\n` or
//! `error: <why>\n`. Only paths are taken, never anything to run.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The app id when `NEVIS_APP_ID` doesn't say (`NEVIS_APP_ID=dev.shirvani.Nevis<Suffix>`: an
/// instance of its own, for tests).
pub const DEFAULT_APP_ID: &str = "dev.shirvani.NevisGpui";

pub fn app_id() -> String {
    std::env::var("NEVIS_APP_ID").unwrap_or_else(|_| DEFAULT_APP_ID.to_owned())
}

/// Timing runs and pictures run alone, beside any running nevis-gpui (and keep no session).
pub fn own_process() -> bool {
    ["NEVIS_BENCH", "NEVIS_SNAPSHOT"].iter().any(|var| std::env::var_os(var).is_some())
}

/// A request's largest size: far more paths than a launch is given, small enough to hold.
pub const MAX_REQUEST: usize = 256 * 1024;
/// What every request starts with (a connection that says nothing asks nothing).
const HEADER: &[u8] = b"nevis-open 1\n";
/// Linux's longest path.
const MAX_PATH: usize = 4096;
/// How long either side waits for the other.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// The running instance's socket for `app_id`; `None` without a runtime folder (then each
/// launch runs alone).
pub fn socket_path(app_id: &str) -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    // An app id is letters, digits, dots, dashes and underscores; anything else can't name a file.
    let ok = !app_id.is_empty() && app_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    (runtime.is_absolute() && ok).then(|| runtime.join("nevis").join(format!("{app_id}.sock")))
}

/// Why a hand-over didn't happen.
#[derive(Debug)]
pub enum HandOverError {
    /// Nobody listens: start the app.
    NotRunning,
    /// The running instance didn't take it (or went quiet).
    Failed(String),
}

/// Asks the instance listening on `socket` to open `paths` (absolute), or with none, to come
/// to the front.
pub fn hand_over(socket: &Path, paths: &[PathBuf]) -> Result<(), HandOverError> {
    use HandOverError::*;
    let mut stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        // No socket, or one left by an instance that died.
        Err(err) if matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => {
            return Err(NotRunning);
        }
        Err(err) => return Err(Failed(err.to_string())),
    };
    let failed = |err: io::Error| Failed(err.to_string());
    stream.set_write_timeout(Some(TIMEOUT)).map_err(failed)?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(failed)?;
    stream.write_all(&encode(paths).map_err(Failed)?).map_err(failed)?;
    stream.shutdown(std::net::Shutdown::Write).map_err(failed)?;
    let mut answer = String::new();
    stream.take(512).read_to_string(&mut answer).map_err(failed)?;
    match answer.strip_suffix('\n') {
        Some("ok") => Ok(()),
        Some(other) => Err(Failed(other.strip_prefix("error: ").unwrap_or(other).to_owned())),
        None => Err(Failed("no answer".into())),
    }
}

/// The request for `paths`.
pub fn encode(paths: &[PathBuf]) -> Result<Vec<u8>, String> {
    let mut out = HEADER.to_vec();
    for path in paths {
        check(path.as_os_str().as_bytes())?;
        out.extend_from_slice(path.as_os_str().as_bytes());
        out.push(0);
    }
    if out.len() > MAX_REQUEST {
        return Err(format!("too many paths at once (over {MAX_REQUEST} bytes)"));
    }
    Ok(out)
}

/// The paths of a request, or why it is refused.
pub fn decode(bytes: &[u8]) -> Result<Vec<PathBuf>, String> {
    if bytes.len() > MAX_REQUEST {
        return Err("request too large".into());
    }
    let bytes = bytes.strip_prefix(HEADER).ok_or("not a nevis request")?;
    let Some(body) = bytes.strip_suffix(&[0]) else {
        return if bytes.is_empty() { Ok(Vec::new()) } else { Err("request cut short".into()) };
    };
    body.split(|&b| b == 0)
        .map(|path| check(path).map(|()| PathBuf::from(OsString::from_vec(path.to_vec()))))
        .collect()
}

/// A path the app may open: absolute and of a length a file can have.
fn check(path: &[u8]) -> Result<(), String> {
    if path.first() != Some(&b'/') {
        return Err("not an absolute path".into());
    }
    if path.len() > MAX_PATH || path.contains(&0) {
        return Err("not a path".into());
    }
    Ok(())
}

/// Holds `path` (made if missing) locked (`flock`) while the file stays open: `None` if another
/// process holds it. The lock goes with the process, however it ends.
pub fn lock(path: &Path) -> io::Result<Option<std::fs::File>> {
    use std::os::fd::AsRawFd;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::File::options().write(true).create(true).truncate(false).open(path)?;
    // SAFETY: the descriptor is the open file's, valid for the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) { Ok(None) } else { Err(err) }
}

/// Who serves this app id.
pub enum Claim {
    /// This process: it listens here now.
    Mine(UnixListener),
    /// Another instance, alive and answering.
    Running,
}

/// Becomes the instance for `socket`, unless a live one already is. A socket left by one
/// that crashed is replaced.
pub fn claim(socket: &Path) -> io::Result<Claim> {
    let dir = socket.parent().ok_or_else(|| io::Error::other("no folder for the socket"))?;
    private_dir(dir)?;
    for _ in 0..2 {
        match UnixListener::bind(socket) {
            Ok(listener) => return Ok(Claim::Mine(listener)),
            Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
                if UnixStream::connect(socket).is_ok() {
                    return Ok(Claim::Running);
                }
                // Nobody answers: stale. Remove it and bind again (once).
                std::fs::remove_file(socket)?;
            }
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other("the socket keeps coming back"))
}

/// `dir` made if missing; it must be a real folder of this user's, then set to 0700.
fn private_dir(dir: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let me = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != me {
        return Err(io::Error::other(format!("{} is not a folder of this user's", dir.display())));
    }
    if meta.mode() & 0o777 != 0o700 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// One request read off `stream` (bounded in size and time), answered, and its paths returned.
pub fn serve(mut stream: UnixStream) -> Option<Vec<PathBuf>> {
    let read = read_request(&mut stream);
    let answer = match &read {
        Ok(_) => "ok\n".to_owned(),
        Err(why) => format!("error: {why}\n"),
    };
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    let _ = stream.write_all(answer.as_bytes());
    read.ok()
}

fn read_request(stream: &mut UnixStream) -> Result<Vec<PathBuf>, String> {
    // A sender that trickles or says nothing must not hold up every later launch.
    let deadline = Instant::now() + TIMEOUT;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out".into());
        }
        stream.set_read_timeout(Some(left)).map_err(|e| e.to_string())?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                if bytes.len() > MAX_REQUEST {
                    return Err("request too large".into());
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) if matches!(err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err("timed out".into());
            }
            Err(err) => return Err(err.to_string()),
        }
    }
    decode(&bytes)
}

/// Each argument as an absolute path, relative ones against the sender's folder.
pub fn absolute(args: impl IntoIterator<Item = OsString>) -> Vec<PathBuf> {
    args.into_iter()
        .map(PathBuf::from)
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nevis-instance-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("nevis").join("dev.shirvani.NevisOne.sock")
    }

    #[test]
    fn paths_go_through_as_they_are() {
        let paths = vec![PathBuf::from("/home/a/یادداشت.md"), PathBuf::from("/tmp/a b\nc")];
        assert_eq!(decode(&encode(&paths).unwrap()).unwrap(), paths);
        assert_eq!(decode(HEADER).unwrap(), Vec::<PathBuf>::new());
        assert!(decode(b"").is_err(), "a connection that says nothing asks nothing");
        assert!(decode(b"/a.md\0").is_err(), "no header");
    }

    fn request(body: &[u8]) -> Vec<u8> {
        [HEADER, body].concat()
    }

    #[test]
    fn what_is_not_an_absolute_path_is_refused() {
        assert!(decode(&request(b"relative.md\0")).is_err());
        assert!(decode(&request(b"/a\0\0")).is_err(), "an empty path");
        assert!(decode(&request(b"/a\0/b")).is_err(), "cut short");
        assert!(decode(&request(b"--service\0")).is_err());
        assert!(encode(&[PathBuf::from("a.md")]).is_err());
        let long = format!("/{}\0", "a".repeat(MAX_PATH));
        assert!(decode(&request(long.as_bytes())).is_err());
    }

    #[test]
    fn an_oversize_request_is_refused() {
        let many: Vec<PathBuf> = (0..MAX_REQUEST / 100 + 10).map(|i| PathBuf::from(format!("/{i:0>98}"))).collect();
        assert!(encode(&many).is_err());
        let mut bytes = HEADER.to_vec();
        for path in &many {
            bytes.extend_from_slice(path.as_os_str().as_bytes());
            bytes.push(0);
        }
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn socket_names_come_from_plain_app_ids_only() {
        assert!(socket_path("../../x").is_none());
        assert!(socket_path("").is_none());
        assert!(socket_path("a/b").is_none());
    }

    #[test]
    fn a_second_launch_hands_over_and_a_stale_socket_is_replaced() {
        let socket = temp("handover");
        let none = hand_over(&socket, &[]);
        assert!(matches!(none, Err(HandOverError::NotRunning)), "{none:?}");
        let Claim::Mine(listener) = claim(&socket).unwrap() else { panic!("nobody ran") };
        let dir = socket.parent().unwrap();
        assert_eq!(std::fs::metadata(dir).unwrap().mode() & 0o777, 0o700);
        assert!(matches!(claim(&socket).unwrap(), Claim::Running));
        let server = std::thread::spawn(move || {
            let mut got = Vec::new();
            for stream in listener.incoming().take(3) {
                got.push(serve(stream.unwrap()));
            }
            got
        });
        // The probe `claim` made above is the first connection: it says nothing, so asks nothing.
        let paths = vec![PathBuf::from("/tmp/a.md"), PathBuf::from("/tmp/notes")];
        hand_over(&socket, &paths).unwrap();
        let mut raw = UnixStream::connect(&socket).unwrap();
        raw.write_all(&request(b"not/absolute\0")).unwrap();
        raw.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        raw.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "error: not an absolute path\n");
        let got = server.join().unwrap();
        assert_eq!(got, vec![None, Some(paths), None]);

        // The listener is gone, its socket file left behind (as after a crash).
        assert!(socket.exists());
        assert!(matches!(hand_over(&socket, &[]), Err(HandOverError::NotRunning)));
        assert!(matches!(claim(&socket).unwrap(), Claim::Mine(_)));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn only_one_process_holds_the_lock_until_it_lets_go() {
        let path = temp("lock").with_file_name("lock");
        let held = lock(&path).unwrap();
        assert!(held.is_some());
        // Another open of the file stands for a second process (flock is per open file).
        assert!(lock(&path).unwrap().is_none());
        drop(held);
        assert!(lock(&path).unwrap().is_some());
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_silent_sender_times_out() {
        let socket = temp("silent");
        let Claim::Mine(listener) = claim(&socket).unwrap() else { panic!("nobody ran") };
        let _quiet = UnixStream::connect(&socket).unwrap();
        let started = Instant::now();
        let (stream, _) = listener.accept().unwrap();
        assert_eq!(serve(stream), None);
        assert!(started.elapsed() < TIMEOUT + Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(socket.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_folder_of_someone_else_or_a_link_is_refused() {
        let socket = temp("link");
        let root = socket.parent().unwrap().parent().unwrap();
        std::fs::create_dir_all(root).unwrap();
        std::os::unix::fs::symlink("/tmp", socket.parent().unwrap()).unwrap();
        assert!(claim(&socket).is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
