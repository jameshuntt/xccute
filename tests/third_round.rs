//! Third round: the promises of the README, with hostile words, weak keys and waits at their ends.

use std::io::{self, Write};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use xccute::contract::CommandPreview;
use xccute::hold::{how_long, HoldState, Holdable, Taken};
use xccute::{
    CommandChain, CommandChainSnapshot, CommandSpec, ExitDisposition, ExitStatusPolicy, ExitStatusRule, Hold, LineChain,
    RawCommand,
};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("xccute-third-round-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn shells() -> Vec<&'static str> {
    ["/bin/sh", "/bin/bash", "/bin/dash", "/bin/zsh"].into_iter().filter(|s| std::path::Path::new(s).exists()).collect()
}

const WORDS: &[&str] = &[
    "", " ", "a b", "'", "''", "\"", "a'b", "'a'", "\\", "\\'", "$HOME", "${x}", "$(id)", "`id`", "*", "?", "[a]", "~", "~root",
    "a;b", "a&b", "a|b", "<x", ">x", "(", ")", "{a,b}", "!", "!!", "#x", "x#y", "=x", "a=b", "-n", "-e", "--", "\n", "a\nb", "\t",
    "\r\n", "\u{202e}abc", "\u{2066}x\u{2069}", "é", "日本", "%s", "%", "a\\nb", "\u{7f}", "\u{1b}[31m", "^", "a^b", "@", ":", ",",
    "+", ".", "..", "/", "x y z", "  lead", "trail  ", "$", "$$", "$1", "${", "'\"'", "\\\n", "a\u{a0}b", "&&", "||", ";;", "|&",
];

/// What a shell makes of `line`: its words, as `printf '%s\0'` prints them.
fn words_of(shell: &str, line: &str) -> Vec<Vec<u8>> {
    let out = Command::new(shell).arg("-c").arg(line).output().unwrap();
    assert!(out.status.success(), "{shell} -c {line:?}: {}", String::from_utf8_lossy(&out.stderr));
    let mut words: Vec<Vec<u8>> = out.stdout.split(|b| *b == 0).map(<[u8]>::to_vec).collect();
    words.pop();
    words
}

#[test]
fn a_snapshot_line_is_read_by_every_shell_as_the_words_it_was_made_of() {
    let mut cases = 0;
    for chunk in WORDS.chunks(7) {
        let mut args = vec!["%s\\0"];
        args.extend_from_slice(chunk);
        let expected: Vec<Vec<u8>> = chunk.iter().map(|w| w.as_bytes().to_vec()).collect();
        // the facade's snapshot text
        let chain = CommandChain::new().then(CommandSpec::new("printf").args(args.clone()));
        let line = chain.snapshot().steps[0].clone();
        // the contract's line
        let preview = CommandPreview::of("printf", args.clone());
        let shell_line = preview.shell_line().expect("no NUL, all UTF-8");
        for shell in shells() {
            assert_eq!(words_of(shell, &line), expected, "{shell}: {line:?}");
            assert_eq!(words_of(shell, &shell_line), expected, "{shell}: {shell_line:?}");
            cases += 2 * chunk.len();
        }
        // and the chain restored from the snapshot runs the same line
        let restored = CommandChain::restore(&chain.snapshot());
        assert_eq!(restored.snapshot().steps, chain.snapshot().steps);
    }
    assert!(cases >= 2 * WORDS.len());
}

#[test]
fn a_program_with_the_name_of_a_shell_word_is_run_as_a_program() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("programs");
    let names = [
        "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until", "do", "done", "in", "function", "select",
        "time", "coproc", "!", "{", "}", "[[", "]]", "a=b", "=x", "x=", "foreach", "end", "repeat", "nocorrect", "noglob",
        "namespace", "always",
    ];
    for name in names {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\nprintf 'ran:%s:%s' '{name}' \"$1\"\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path_var = format!("{}:/usr/bin:/bin", dir.display());
    let mut faults = Vec::new();
    for name in names {
        let expected = format!("ran:{name}:arg");
        let chain = CommandChain::new().then(CommandSpec::new(name).arg("arg"));
        let facade = chain.snapshot().steps[0].clone();
        let contract = CommandPreview::of(name, ["arg"]).shell_line().unwrap();
        for shell in shells() {
            // zsh takes `noglob` as a word in front of a command also when it is quoted, as every
            // shell takes the name of a builtin: no quoting makes a program of it.
            if shell.ends_with("zsh") && name == "noglob" {
                continue;
            }
            // The facade promises a POSIX shell; the contract's line names zsh's words too.
            let lines: &[(&str, &String)] =
                if shell.ends_with("zsh") { &[("contract", &contract)] } else { &[("facade", &facade), ("contract", &contract)] };
            for (which, line) in lines {
                let out = Command::new(shell).arg("-c").arg(line.as_str()).env("PATH", &path_var).output().unwrap();
                if out.stdout != expected.as_bytes() {
                    faults.push(format!("{which} {shell} -c {line:?}: {:?} {:?}", String::from_utf8_lossy(&out.stdout), out.status.code()));
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(faults.is_empty(), "{} lines were not run as their program:\n{}", faults.len(), faults.join("\n"));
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

#[test]
fn signatures_at_their_ends() {
    let dir = scratch("sign");
    let path = dir.join("snap.json");
    let chain = CommandChain::new().then(RawCommand("echo hi".into()));
    chain.snapshot().save(path.to_str().unwrap()).unwrap();
    let secret = [7u8; 32];
    let signature = chain.sign_snapshot(&secret, path.to_str().unwrap()).unwrap();
    let public = ed25519_public(&secret);
    let p = path.to_str().unwrap();
    assert!(CommandChain::verify_snapshot(p, &signature.to_bytes(), &public));
    let hex: String = signature.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    assert!(CommandChain::verify_snapshot(p, hex.as_bytes(), &public));
    assert!(CommandChain::verify_snapshot(p, hex.to_uppercase().as_bytes(), &public));
    // every wrong length, of the signature and of the key
    for len in [0usize, 1, 31, 32, 33, 63, 65, 127, 129, 4096] {
        assert!(!CommandChain::verify_snapshot(p, &vec![b'0'; len], &public), "signature of {len}");
        assert!(!CommandChain::verify_snapshot(p, &signature.to_bytes(), &vec![1u8; len]) || len == 32, "key of {len}");
        assert!(chain.sign_snapshot(&vec![7u8; len], p).is_err() || len == 32, "secret of {len}");
    }
    // one bit of the file, of the signature, of the key
    let mut flipped = signature.to_bytes();
    flipped[5] ^= 1;
    assert!(!CommandChain::verify_snapshot(p, &flipped, &public));
    let mut other = public;
    other[3] ^= 1;
    assert!(!CommandChain::verify_snapshot(p, &signature.to_bytes(), &other));
    let mut file = std::fs::read(&path).unwrap();
    file.push(b'\n');
    std::fs::write(&path, &file).unwrap();
    assert!(!CommandChain::verify_snapshot(p, &signature.to_bytes(), &public));
    assert!(!CommandChain::verify_snapshot(dir.join("none").to_str().unwrap(), &signature.to_bytes(), &public));
    // a file that is not text is signed by nobody and verified as bytes
    std::fs::write(&path, [0xff, 0xfe, 0]).unwrap();
    assert!(chain.sign_snapshot(&secret, p).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The public key of a secret, from a signature made with it (the last 32 bytes of the key pair are
/// not exposed, so sign and search is not possible): through the crate's own signing call.
fn ed25519_public(secret: &[u8; 32]) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(secret).verifying_key().to_bytes()
}

// ---- snapshots ----------------------------------------------------------------------------

#[test]
fn a_snapshot_changed_anywhere_does_not_verify() {
    let dir = scratch("snap");
    let chain = CommandChain::new()
        .then(RawCommand("echo 'a\nb'".into()))
        .then(CommandSpec::new("printf").args(["\u{202e}", "", "a b"]))
        .context("ctx\n\u{2066}")
        .log_to_file("log\0file");
    let snapshot = chain.snapshot();
    assert!(snapshot.verify());
    let path = dir.join("s.json");
    snapshot.save(path.to_str().unwrap()).unwrap();
    let loaded = CommandChainSnapshot::load(path.to_str().unwrap()).unwrap();
    assert!(loaded.verify());
    assert_eq!(loaded.steps, snapshot.steps);
    assert_eq!(loaded.hash, snapshot.hash);
    let mut changed = loaded.clone();
    changed.steps[0].push(' ');
    assert!(!changed.verify());
    let mut changed = loaded.clone();
    changed.steps.swap(0, 1);
    assert!(!changed.verify());
    let mut changed = loaded.clone();
    changed.dry_run = !changed.dry_run;
    assert!(!changed.verify());
    let mut changed = loaded.clone();
    changed.metadata.insert(String::new(), String::new());
    assert!(!changed.verify());
    let mut changed = loaded.clone();
    changed.context = None;
    assert!(!changed.verify());
    let mut changed = loaded.clone();
    changed.hash = changed.hash.to_uppercase();
    assert!(!changed.verify() || changed.hash == loaded.hash);
    // every cut of the file is refused or is not this snapshot
    let text = std::fs::read(&path).unwrap();
    for cut in 0..text.len() {
        std::fs::write(&path, &text[..cut]).unwrap();
        match CommandChainSnapshot::load(path.to_str().unwrap()) {
            Err(e) => assert!(matches!(e.kind(), io::ErrorKind::InvalidData), "{cut}: {e}"),
            Ok(s) => assert!(!s.verify() || s.hash == snapshot.hash, "{cut}"),
        }
    }
    // a loaded chain never runs by itself
    std::fs::write(&path, &text).unwrap();
    let chain = CommandChain::load_snapshot(path.to_str().unwrap()).unwrap();
    assert!(chain.dry_run);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- holds --------------------------------------------------------------------------------

#[derive(Debug)]
struct Counted {
    tries: Arc<AtomicUsize>,
    /// Busy this many times, then what `then` says.
    busy: usize,
    then: fn() -> io::Result<Taken>,
}

impl Holdable for Counted {
    fn name(&self) -> String {
        "counted".into()
    }
    fn try_take(&self) -> io::Result<Taken> {
        let n = self.tries.fetch_add(1, Ordering::SeqCst);
        if n < self.busy {
            Ok(Taken::Busy)
        } else {
            (self.then)()
        }
    }
}

fn line(words: &[&str]) -> CommandPreview {
    CommandPreview::new(words[0].into(), words[1..].iter().map(Into::into).collect())
}

#[test]
fn a_hold_waits_as_long_as_it_says_and_tries_no_more_often_than_its_backoff() {
    let lines = || LineChain::new("lines").then("one", &line(&["true"]), ExitStatusPolicy::new());
    let held: fn() -> io::Result<Taken> = || Ok(Taken::Held(Box::new(())));
    let never: fn() -> io::Result<Taken> = || Ok(Taken::Busy);
    let broken: fn() -> io::Result<Taken> = || Err(io::Error::other("the disk is gone"));

    // no wait at all: one try
    let tries = Arc::new(AtomicUsize::new(0));
    let hold = Hold::new("h", Counted { tries: tries.clone(), busy: usize::MAX, then: never }, lines()).timeout(Duration::ZERO);
    let walked = hold.walk(&mut |_| Some(0)).unwrap();
    assert_eq!(walked.state, HoldState::Busy { waited: Duration::ZERO });
    assert_eq!(tries.load(Ordering::SeqCst), 1);
    assert!(walked.walked.is_empty() && walked.failed());

    // a wait of 60 ms, tried every 20 ms: a handful of tries, not thousands
    let tries = Arc::new(AtomicUsize::new(0));
    let hold = Hold::new("h", Counted { tries: tries.clone(), busy: usize::MAX, then: never }, lines())
        .timeout(Duration::from_millis(60))
        .retry_backoff(Duration::from_millis(20));
    let start = Instant::now();
    let walked = hold.walk(&mut |_| Some(0)).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(60) && start.elapsed() < Duration::from_secs(5));
    assert!(matches!(walked.state, HoldState::Busy { .. }));
    assert!((2..=8).contains(&tries.load(Ordering::SeqCst)), "{}", tries.load(Ordering::SeqCst));

    // no backoff: the wait still ends at the timeout
    let tries = Arc::new(AtomicUsize::new(0));
    let hold = Hold::new("h", Counted { tries: tries.clone(), busy: usize::MAX, then: never }, lines())
        .timeout(Duration::from_millis(30))
        .retry_backoff(Duration::ZERO);
    let start = Instant::now();
    assert!(matches!(hold.walk(&mut |_| Some(0)).unwrap().state, HoldState::Busy { .. }));
    assert!(start.elapsed() < Duration::from_secs(5));

    // for ever, and taken at the third try
    let tries = Arc::new(AtomicUsize::new(0));
    let hold = Hold::new("h", Counted { tries: tries.clone(), busy: 2, then: held }, lines())
        .timeout(Duration::MAX)
        .retry_backoff(Duration::from_millis(1));
    let walked = hold.walk(&mut |_| Some(0)).unwrap();
    assert_eq!((walked.state.clone(), tries.load(Ordering::SeqCst)), (HoldState::Held, 3));
    assert!(!walked.failed());

    // a try that fails: no line runs, and it says why
    let tries = Arc::new(AtomicUsize::new(0));
    let hold = Hold::new("h", Counted { tries: tries.clone(), busy: 1, then: broken }, lines()).retry_backoff(Duration::from_millis(1));
    let mut ran = 0;
    let walked = hold.walk(&mut |_| {
        ran += 1;
        Some(0)
    })
    .unwrap();
    assert_eq!(walked.state, HoldState::Failed { why: "counted: the disk is gone".into() });
    assert_eq!(ran, 0);

    assert_eq!(how_long(Duration::ZERO), "0 s");
    assert_eq!(how_long(Duration::from_millis(1500)), "1500 ms");
    assert_eq!(how_long(Duration::from_nanos(1)), "0 ms");
    assert_eq!(how_long(Duration::MAX), format!("{} ms", Duration::MAX.as_millis()));
}

#[test]
fn chains_that_jump() {
    let jump = |to: &str| ExitStatusPolicy::new().with_rule(ExitStatusRule::rejected_code(75, ExitDisposition::JumpTo(to.into()), "busy"));
    // to itself: an error, after a number of steps that is bounded
    let chain = LineChain::new("c").then("a", &line(&["a"]), jump("a"));
    assert!(chain.check().is_ok());
    let mut runs = 0;
    let error = chain
        .walk(|_| {
            runs += 1;
            Some(75)
        })
        .unwrap_err();
    assert!(runs <= 4, "{runs}");
    assert!(error.contains("did not end"), "{error}");
    // no steps: nothing walked, nothing wrong
    let empty = LineChain::new("e");
    assert_eq!(empty.check(), Ok(()));
    assert_eq!(empty.walk(|_| None).unwrap(), Vec::new());
    assert!(empty.shown().is_empty());
    // a line that never starts stops the chain
    let chain = LineChain::new("c").then("a", &line(&["a"]), ExitStatusPolicy::new()).then("b", &line(&["b"]), ExitStatusPolicy::new());
    let walked = chain.walk(|_| None).unwrap();
    assert_eq!(walked.len(), 1);
    assert!(!walked[0].decision.status.accepted);
    // every code a process can end with
    for code in [i32::MIN, -1, 0, 1, 75, 255, 256, i32::MAX] {
        let walked = chain.walk(|_| Some(code)).unwrap();
        assert_eq!(walked.len(), if code == 0 { 2 } else { 1 }, "{code}");
    }
    // a hold inside a hold, a rollback that jumps nowhere
    let inner = Hold::new("in", xccute::LockFile::new("/no/such/dir/x.lock"), LineChain::new("l").then("a", &line(&["a"]), jump("nowhere")));
    let outer = Hold::new("out", xccute::LockFile::new("/no/such/dir/y.lock"), LineChain::new("m").hold(inner));
    let chain = LineChain::new("c").hold(outer);
    assert!(chain.check().unwrap_err().contains("nowhere"));
    let mut out = io::sink();
    let _ = writeln!(out, "{:?}", chain.walk(|_| Some(75)));
}
