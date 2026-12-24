//! Third round: the promises of the README, with hostile words, weak keys and waits at their ends.

use xccute::CommandChain;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("xccute-third-round-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ---- signatures ---------------------------------------------------------------------------

#[test]
fn a_key_that_signs_everything_verifies_nothing() {
    let dir = scratch("weak");
    // The neutral point of the curve as a public key, and as the first half of a signature
    // whose second half is zero: without a strict check it "signs" every message.
    let mut point = [0u8; 32];
    point[0] = 1;
    let mut signature = [0u8; 64];
    signature[..32].copy_from_slice(&point);
    let mut verified = Vec::new();
    for (i, text) in ["one snapshot", "another snapshot", ""].iter().enumerate() {
        let path = dir.join(format!("s{i}.json"));
        std::fs::write(&path, text).unwrap();
        if CommandChain::verify_snapshot(path.to_str().unwrap(), &signature, &point) {
            verified.push(*text);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(verified.is_empty(), "one signature of one key was accepted for {verified:?}");
}
