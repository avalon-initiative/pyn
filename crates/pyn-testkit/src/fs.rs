//! Copying fixture trees into a test's temporary directory.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Copies the tree at `from` to `to`: symbolic links stay links, and every file becomes owner-writable, since
/// fixtures may be checked in or unpacked read-only.
pub fn copy_dir(from: &Path, to: &Path) {
    copy_dir_renaming(from, to, &|name| name.to_owned());
}

/// `copy_dir`, with each entry named `rename(name)` in the copy.
pub fn copy_dir_renaming(from: &Path, to: &Path, rename: &dyn Fn(&OsStr) -> OsString) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(rename(&entry.file_name()));
        let kind = entry.file_type().unwrap();
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(entry.path()).unwrap(), &target).unwrap();
        } else if kind.is_dir() {
            copy_dir_renaming(&entry.path(), &target, rename);
        } else {
            fs::copy(entry.path(), &target).unwrap();
            let mut perms = fs::metadata(&target).unwrap().permissions();
            perms.set_mode(perms.mode() | 0o600);
            fs::set_permissions(&target, perms).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_files_links_and_directories_writable() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("from");
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::write(from.join("sub/a"), "a").unwrap();
        fs::set_permissions(from.join("sub/a"), fs::Permissions::from_mode(0o444)).unwrap();
        std::os::unix::fs::symlink("sub/a", from.join("link")).unwrap();
        let to = tmp.path().join("to");
        copy_dir(&from, &to);
        assert_eq!(fs::read_to_string(to.join("sub/a")).unwrap(), "a");
        let mode = fs::metadata(to.join("sub/a")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
        assert_eq!(fs::read_link(to.join("link")).unwrap(), Path::new("sub/a"));
    }

    #[test]
    fn entries_can_be_renamed() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("from");
        fs::create_dir_all(from.join("d")).unwrap();
        fs::write(from.join("d/dot-x"), "x").unwrap();
        let to = tmp.path().join("to");
        copy_dir_renaming(&from, &to, &|n| {
            if n == "dot-x" {
                ".x".into()
            } else {
                n.to_owned()
            }
        });
        assert_eq!(fs::read_to_string(to.join("d/.x")).unwrap(), "x");
    }
}
