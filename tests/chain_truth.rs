//! What a chain runs is what it was given, what a snapshot says is what it holds, and what a hold reports is what
//! happened. Every process and file here is this test's own.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use xccute::contract::{CommandPreview, CompositeShellCommand, ValidatedCommand};
use xccute::{
    CommandChain, CommandChainSnapshot, CommandError, ExitDisposition, ExitStatusPolicy, ExitStatusRule, Hold, HoldState, Holdable, LineChain,
    MkdirBuilder, RawCommand, Taken,
};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xccute-chain-truth-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An argv command: `program` and its words, the codes it accepts.
struct Argv(&'static str, Vec<OsString>, &'static [i32]);
impl CompositeShellCommand for Argv {
    fn program(&self) -> &OsStr {
        OsStr::new(self.0)
    }
    fn push_args(&self, out: &mut Vec<OsString>) {
        out.extend(self.1.iter().cloned());
    }
    fn ok_codes(&self) -> &'static [i32] {
        self.2
    }
}
impl ValidatedCommand for Argv {}

fn text(path: &std::path::Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn an_argv_command_in_a_chain_never_meets_a_shell() {
    let dir = folder("argv");
    let pwned = dir.join("pwned");
    let word = format!("x; touch {}", text(&pwned));
    let print = || Argv("printf", vec!["%s\n".into(), word.clone().into()], &[0]);

    CommandChain::new().then(print()).run().unwrap();
    assert!(!pwned.exists(), "the word was run as shell text");

    // and not through a snapshot either
    let chain = CommandChain::new().then(print());
    CommandChain::restore(&chain.snapshot()).run().unwrap();
    assert!(!pwned.exists(), "the restored word was run as shell text");
    let file = dir.join("chain.json");
    chain.save_snapshot(text(&file), BTreeMap::new()).unwrap();
    CommandChain::restore(&CommandChainSnapshot::load(text(&file)).unwrap()).run().unwrap();
    assert!(!pwned.exists(), "the loaded word was run as shell text");
}

#[test]
fn a_shell_line_in_a_snapshot_stays_the_line_it_was() {
    let chain = CommandChain::new().then(RawCommand("echo $HOME | cat".into())).then(MkdirBuilder::new("a b").parents()).then(Argv("ls", vec!["-l".into(), "/tmp".into()], &[0]));
    assert_eq!(chain.snapshot().steps, ["echo $HOME | cat", "mkdir -p a b", "ls -l /tmp"]);
}

#[test]
fn a_command_s_own_codes_decide_in_a_chain() {
    let ends = |code: &str, ok| Argv("sh", vec!["-c".into(), format!("exit {code}").into()], ok);
    CommandChain::new().then(ends("3", &[0, 3])).run().expect("3 is accepted");
    assert!(matches!(CommandChain::new().then(ends("0", &[3])).run(), Err(CommandError::ExitFailure(Some(0)))));
}

#[test]
fn a_snapshot_verifies_until_it_is_changed() {
    let dir = folder("snapshot");
    let snapshot = CommandChain::new().then(RawCommand("echo one".into())).context("c").snapshot();
    assert!(snapshot.verify());
    let file = dir.join("snapshot.json");
    snapshot.save(text(&file)).unwrap();
    let loaded = CommandChainSnapshot::load(text(&file)).unwrap();
    assert!(loaded.verify());
    assert_eq!(loaded.clone().with_hash().hash, loaded.hash, "hashed twice is hashed once");

    let mut changed = loaded.clone();
    changed.steps[0] = "echo two".into();
    assert!(!changed.verify());
    let mut unhashed = loaded;
    unhashed.hash.clear();
    assert!(!unhashed.verify());

    // the other way to save makes the same hash
    CommandChain::new().then(RawCommand("echo one".into())).save_snapshot(text(&file), BTreeMap::from([("k".into(), "v".into())])).unwrap();
    assert!(CommandChainSnapshot::load(text(&file)).unwrap().verify());
}

#[test]
fn a_snapshot_file_that_is_not_one_is_an_error() {
    let dir = folder("not-one");
    let file = dir.join("broken.json");
    for broken in ["", "{", "[]", "{\"steps\": []}", "null"] {
        std::fs::write(&file, broken).unwrap();
        let error = CommandChainSnapshot::load(text(&file)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{broken}: {error}");
    }
}

/// RFC 8032 test 1's key pair.
const SECRET: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const PUBLIC: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

#[test]
fn a_signature_is_of_the_file_and_anything_else_is_false() {
    let dir = folder("signed");
    let file = dir.join("snapshot.json");
    let chain = CommandChain::new().then(RawCommand("echo one".into()));
    chain.snapshot().save(text(&file)).unwrap();
    let (secret, public) = (hex::decode(SECRET).unwrap(), hex::decode(PUBLIC).unwrap());
    let signature = chain.sign_snapshot(&secret, text(&file)).unwrap().to_bytes();
    let verify = |path: &std::path::Path, signature: &[u8], public: &[u8]| CommandChain::verify_snapshot(text(path), signature, public);

    assert!(verify(&file, &signature, &public), "the 64 bytes that signing gives");
    assert!(verify(&file, hex::encode(signature).as_bytes(), &public), "or their hex");
    for wrong in [&b""[..], b"zz", &signature[..63], &[0; 64], &[b'g'; 128], &[0xff; 200]] {
        assert!(!verify(&file, wrong, &public), "{wrong:?}");
    }
    for wrong in [&b""[..], &public[..31], &[0xff; 32], &secret] {
        assert!(!verify(&file, &signature, wrong), "{wrong:?}");
    }
    for wrong in [&b""[..], &secret[..31]] {
        assert!(chain.sign_snapshot(wrong, text(&file)).is_err());
    }
    std::fs::write(&file, "changed").unwrap();
    assert!(!verify(&file, &signature, &public));

    // a file that is not there is not a file that is empty
    let empty = dir.join("empty");
    std::fs::write(&empty, "").unwrap();
    let of_nothing = chain.sign_snapshot(&secret, text(&empty)).unwrap().to_bytes();
    assert!(verify(&empty, &of_nothing, &public));
    assert!(!verify(&dir.join("missing"), &of_nothing, &public));
}

/// A resource someone else holds for so many tries.
#[derive(Debug)]
struct BusyFor(std::sync::atomic::AtomicU32);
impl Holdable for BusyFor {
    fn name(&self) -> String {
        "slot".into()
    }
    fn try_take(&self) -> std::io::Result<Taken> {
        use std::sync::atomic::Ordering::SeqCst;
        Ok(if self.0.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() { Taken::Busy } else { Taken::Held(Box::new(())) })
    }
}
fn busy_for(tries: u32) -> BusyFor {
    BusyFor(tries.into())
}

fn lines(id: &str, words: &[&str]) -> LineChain {
    words.iter().fold(LineChain::new(id), |chain, word| chain.then(word, &CommandPreview::new((*word).into(), vec![]), ExitStatusPolicy::new()))
}

#[test]
fn a_hold_told_to_wait_for_ever_waits() {
    let hold = Hold::new("h", busy_for(3), lines("l", &["a"])).timeout(Duration::MAX).retry_backoff(Duration::from_millis(1));
    assert_eq!(hold.walk(&mut |_| Some(0)).unwrap().state, HoldState::Held);
}

#[test]
fn a_hold_never_waits_past_its_timeout() {
    let hold = Hold::new("h", busy_for(u32::MAX), lines("l", &["a"])).timeout(Duration::from_millis(50)).retry_backoff(Duration::from_secs(5));
    let started = Instant::now();
    let walked = hold.walk(&mut |_| Some(0)).unwrap();
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    assert_eq!(walked.state, HoldState::Busy { waited: Duration::from_millis(50) });
    // no timeout is one try
    let once = Hold::new("h", busy_for(1), lines("l", &["a"])).timeout(Duration::ZERO);
    assert_eq!(once.walk(&mut |_| Some(0)).unwrap().state, HoldState::Busy { waited: Duration::ZERO });
}

#[test]
fn a_rollback_that_failed_is_not_called_rolled_back() {
    let hold = Hold::new("swap", busy_for(0), lines("l", &["install"])).rollback(lines("r", &["restore", "start"]));
    let reason = |fails: &[&str]| {
        let walked = hold.walk(&mut |op| Some(i32::from(fails.contains(&op.logical_id.as_str())))).unwrap();
        hold.decision(&walked).reason
    };
    assert_eq!(reason(&["install"]), "swap failed holding slot; rolled back");
    assert_eq!(reason(&["install", "restore"]), "swap failed holding slot; its rollback failed too");
    assert_eq!(reason(&["install", "start"]), "swap failed holding slot; its rollback failed too");
    assert_eq!(reason(&[]), "swap ran holding slot");
}

#[test]
fn lines_that_cannot_go_on_are_rolled_back_too() {
    let jump = ExitStatusPolicy::new().with_rule(ExitStatusRule::accepted_code(0, ExitDisposition::JumpTo("nowhere".into()), "on"));
    let broken = lines("l", &["install"]).then("next", &CommandPreview::new("next".into(), vec![]), jump);
    let hold = Hold::new("swap", busy_for(0), broken).rollback(lines("r", &["restore"]));
    let mut ran = Vec::new();
    let error = hold
        .walk(&mut |op| {
            ran.push(op.logical_id.clone());
            Some(0)
        })
        .unwrap_err();
    assert_eq!(ran, ["install", "next", "restore"], "what ran is undone");
    assert!(error.contains("no step nowhere to jump to"), "{error}");
}
