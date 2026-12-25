//! Where a snapshot can be saved: what the caller may write is written, what it may not is refused.
#![cfg(unix)]

use std::fs::{self, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use xccute::{CommandChain, CommandChainSnapshot, RawCommand};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xccute-places-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

/// Whether permissions stop this process: they do not stop root.
fn stopped(dir: &Path) -> bool {
    mode(dir, 0o555);
    let stopped = fs::write(dir.join("probe"), "").is_err();
    mode(dir, 0o755);
    if !stopped {
        eprintln!("skipped: permissions do not stop this user");
    }
    stopped
}

#[test]
fn a_snapshot_in_a_directory_that_cannot_be_written_is_still_saved() {
    let dir = scratch("closed-directory");
    if !stopped(&dir) {
        return;
    }
    let file = dir.join("s.json");
    let path = file.to_str().unwrap();
    // longer than what replaces it: nothing of it is left behind
    CommandChain::new().then(RawCommand("true ".repeat(500))).snapshot().save(path).unwrap();
    mode(&dir, 0o555);
    let new = CommandChain::new().then(RawCommand("exit 3".into())).snapshot();
    let saved = new.save(path);
    mode(&dir, 0o755);
    saved.unwrap();
    let read = CommandChainSnapshot::load(path).unwrap();
    assert!(read.verify() && read.hash == new.hash);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_read_only_snapshot_is_not_replaced() {
    let dir = scratch("read-only");
    if !stopped(&dir) {
        return;
    }
    let file = dir.join("s.json");
    let path = file.to_str().unwrap();
    CommandChain::new().then(RawCommand("true".into())).snapshot().save(path).unwrap();
    let old = fs::read(&file).unwrap();
    mode(&file, 0o444);
    let refused = CommandChain::new().then(RawCommand("exit 3".into())).snapshot().save(path);
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(fs::read(&file).unwrap(), old);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}
