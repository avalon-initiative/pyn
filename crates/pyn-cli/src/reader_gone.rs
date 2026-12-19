//! Ends a long-running command soon after the reader of its output is gone, without waiting for the next write.

use std::time::Duration;

const CHECK_EVERY: Duration = Duration::from_secs(2);

/// Checks standard output every few seconds; once its pipe has no reader the process exits quietly.
/// A terminal or a file is never treated as closed.
pub fn end_when_stdout_closes() {
    if !is_pipe() {
        return;
    }
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(CHECK_EVERY);
            if closed() {
                crate::workspace_lock::exit(0);
            }
        }
    });
}

#[cfg(unix)]
fn is_pipe() -> bool {
    use rustix::fs::FileType;
    rustix::fs::fstat(rustix::stdio::stdout()).is_ok_and(|s| {
        matches!(
            FileType::from_raw_mode(s.st_mode),
            FileType::Fifo | FileType::Socket
        )
    })
}

#[cfg(unix)]
fn closed() -> bool {
    use rustix::event::{PollFd, PollFlags, poll};
    let out = rustix::stdio::stdout();
    let mut fds = [PollFd::new(&out, PollFlags::empty())];
    let zero = rustix::event::Timespec::default();
    poll(&mut fds, Some(&zero)).is_ok()
        && fds[0]
            .revents()
            .intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL)
}

#[cfg(windows)]
fn is_pipe() -> bool {
    use std::io::IsTerminal;
    use std::os::windows::io::AsHandle;
    let out = std::io::stdout();
    if out.is_terminal() {
        return false;
    }
    let file = out
        .as_handle()
        .try_clone_to_owned()
        .map(std::fs::File::from);
    !file.and_then(|f| f.metadata()).is_ok_and(|m| m.is_file())
}

/// A zero-length write to a pipe whose reader has gone fails on Windows; to a live one it does nothing.
#[cfg(windows)]
fn closed() -> bool {
    use std::io::Write;
    use std::os::windows::io::AsHandle;
    std::io::stdout()
        .as_handle()
        .try_clone_to_owned()
        .map(std::fs::File::from)
        .and_then(|mut f| f.write(&[]))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
}

#[cfg(not(any(unix, windows)))]
fn is_pipe() -> bool {
    false
}

#[cfg(not(any(unix, windows)))]
fn closed() -> bool {
    false
}
