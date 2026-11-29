//! Writes an executable shell script that can be run at once.
//! A concurrent fork may still hold the write descriptor, which fails `exec` with ETXTBSY (os error 26).

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Writes `#!/bin/sh` plus `body` to `path`, then waits until the file can be executed.
pub fn write_script(path: &Path, body: &str) {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o755)
        .open(path)
        .unwrap();
    write!(
        f,
        "#!/bin/sh\n[ -n \"$PYN_SCRIPT_PROBE\" ] && exit 0\n{body}"
    )
    .unwrap();
    f.sync_all().unwrap();
    drop(f);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Command::new(path)
            .env("PYN_SCRIPT_PROBE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            r => {
                assert!(r.unwrap().success());
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_script_runs_at_once_and_skips_its_body_for_the_probe() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hello");
        write_script(&path, "echo hello \"$1\"\n");
        let out = Command::new(&path).arg("there").output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "hello there\n");
        let probe = Command::new(&path)
            .env("PYN_SCRIPT_PROBE", "1")
            .output()
            .unwrap();
        assert!(probe.status.success() && probe.stdout.is_empty());
    }
}
