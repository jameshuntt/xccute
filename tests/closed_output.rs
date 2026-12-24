//! A chain or a script whose stdout or stderr has nobody reading it any more.
#![cfg(unix)]
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

use xccute::{CommandChain, RawCommand, ScriptBuilder};

/// This test binary again, running `case` alone, with one of its two streams a
/// pipe whose reader goes away once the case has begun. What the case saw is in
/// the file it is given.
fn with_closed(stream: &str, case: &str) -> String {
    let report = std::env::temp_dir().join(format!("xccute-closed-{case}-{}", std::process::id()));
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", case, "--ignored", "--nocapture", "--test-threads=1"]).env("CLOSED_OUTPUT_REPORT", &report);
    child.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    if stream == "stderr" { child.stderr(Stdio::piped()) } else { child.stdout(Stdio::piped()) };
    let mut child = child.spawn().unwrap();
    let reader: Box<dyn Read> = match child.stderr.take() {
        Some(stderr) => Box::new(stderr),
        None => Box::new(child.stdout.take().unwrap()),
    };
    let mut reader = BufReader::new(reader).lines();
    assert!(reader.any(|line| line.unwrap().contains("begun")), "the case did not begin");
    drop(reader);
    // the case waits for its stdin to end, so it goes on with nobody reading
    drop(child.stdin.take());
    child.wait().unwrap();
    let said = std::fs::read_to_string(&report).unwrap_or_default();
    let _ = std::fs::remove_file(&report);
    said
}

fn begin() -> std::path::PathBuf {
    println!("begun");
    eprintln!("begun");
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
    std::env::var_os("CLOSED_OUTPUT_REPORT").expect("run by the test beside it").into()
}

#[test]
#[ignore = "run by a_chain_nobody_reads_runs_to_its_end"]
fn case_chain() {
    let report = begin();
    let marked = report.with_extension("ran");
    let touch = RawCommand(format!("touch '{}'", marked.display()));
    let ran = CommandChain::new().context("c").then(RawCommand("true".into())).then(touch).run();
    let second = marked.exists();
    let _ = std::fs::remove_file(&marked);
    std::fs::write(report, format!("ok={} second={second}", ran.is_ok())).unwrap();
}

#[test]
fn a_chain_nobody_reads_runs_to_its_end() {
    assert_eq!(with_closed("stdout", "case_chain"), "ok=true second=true");
}

#[test]
#[ignore = "run by a_dry_run_nobody_reads_is_an_error_and_no_panic"]
fn case_dry_run() {
    let report = begin();
    let error = CommandChain::new().then(RawCommand("true".into())).dry_run().run().unwrap_err();
    std::fs::write(report, error.to_string()).unwrap();
}

#[test]
fn a_dry_run_nobody_reads_is_an_error_and_no_panic() {
    assert_eq!(with_closed("stdout", "case_dry_run"), "IO error: could not print the dry run of `true`: Broken pipe (os error 32)");
}

#[test]
#[ignore = "run by a_script_goes_on_when_nobody_reads_stderr"]
fn case_script() {
    let report = begin();
    let marked = report.with_extension("ran");
    let ran = ScriptBuilder::new("unused").add_line("exit 3").add_line(format!("touch '{}'", marked.display())).run();
    let second = marked.exists();
    let _ = std::fs::remove_file(&marked);
    std::fs::write(report, format!("ok={} second={second}", ran.is_ok())).unwrap();
}

#[test]
fn a_script_goes_on_when_nobody_reads_stderr() {
    assert_eq!(with_closed("stderr", "case_script"), "ok=true second=true");
}
