//! The older chain, its TOML form, nested commands and hand-written subcommands: each rule run once and refused once.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Output;
use std::sync::{Arc, Mutex};

use xccute::nested::{NestedCommand, ShellFragment};
use xccute::{CommandChain, CommandError, MkdirBuilder, RawCommand, ScriptBuilder, ShellCommand, ShellProgram, ShellSubCommand};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xccute-older-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn steps(chain: &CommandChain) -> Vec<String> {
    chain.steps.iter().map(|step| step.command.build()).collect()
}

#[test]
fn a_chain_logs_what_succeeded_and_tells_its_handler_what_failed() {
    let dir = folder("log");
    let log = dir.join("log").display().to_string();
    let told = Arc::new(Mutex::new(Vec::new()));
    let heard = told.clone();
    let chain = CommandChain::new()
        .then(RawCommand("true".into()))
        .when(false, RawCommand("exit 1".into()))
        .when(true, RawCommand("exit 0".into()))
        .and_then(|chain| chain.steps.push(xccute::CommandStep::new(Box::new(RawCommand("exit 4".into())))))
        .then(RawCommand(format!("touch {}", dir.join("after").display())))
        .log_to_file(&log)
        .on_error(move |line| heard.lock().unwrap().push(line.to_string()));
    assert!(matches!(chain.run(), Err(CommandError::ExitFailure(Some(4)))));
    assert_eq!(*told.lock().unwrap(), ["exit 4"]);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "[EXEC] true\n[EXEC] exit 0\n");
    assert!(!dir.join("after").exists());

    let dry = CommandChain::new().then(RawCommand(format!("touch {}", dir.join("dry").display()))).dry_run();
    dry.run().unwrap();
    assert!(!dir.join("dry").exists());
}

type Save = fn(&CommandChain, &str, BTreeMap<String, String>) -> Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_chain_comes_back_from_its_file_as_a_dry_run() {
    let dir = folder("file");
    let chain = CommandChain::new().then(RawCommand("echo one".into())).then(MkdirBuilder::new("a")).context("c").log_to_file("l");
    for (name, save) in [("one", CommandChain::save_snapshot as Save), ("two", CommandChain::save_snapshot2)] {
        let file = dir.join(name).display().to_string();
        save(&chain, &file, BTreeMap::new()).unwrap();
        let loaded = CommandChain::load_snapshot(&file).unwrap();
        assert_eq!(steps(&loaded), ["echo one", "mkdir a"]);
        assert_eq!((loaded.dry_run, loaded.context.as_deref(), loaded.log_file.as_deref()), (true, Some("c"), Some("l")));
        let restored = CommandChain::restore(&xccute::CommandChainSnapshot::load(&file).unwrap());
        assert_eq!((steps(&restored), restored.dry_run, restored.context.as_deref(), restored.log_file.as_deref()), (steps(&chain), false, Some("c"), Some("l")));
    }
    assert!(CommandChain::load_snapshot("/xccute/no/such/file").is_err());
}

#[test]
fn a_toml_script_is_the_same_chain_by_each_of_its_readers() {
    let toml = r#"
        [script]
        path = "s.sh"
        output_dir = "out"
        [[section]]
        title = "One"
        commands = [
          { type = "mkdir", path = "a", parents = true },
          { type = "cd", path = "a" },
          { type = "cargo", subcommand = "new", name = "x", lib = true },
          { type = "cargo", subcommand = "new", name = "y", bin = true },
          { type = "echo", message = "hi there", quoted = true, newline = false },
          { type = "line", value = "true" },
        ]
    "#;
    let expected = ["# ===== One =====", "mkdir -p a", "cd a", "cargo new x --lib", "cargo new y --bin", "echo -n \"hi there\"", "true"];
    let free = xccute::command_chain::chain_from_toml(toml).unwrap();
    assert_eq!(steps(&free), expected);
    assert_eq!(free.context.as_deref(), Some("From TOML"));
    assert_eq!(steps(&CommandChain::chain_from_toml(toml).unwrap()), expected);
    assert_eq!(steps(&CommandChain::chain_from_toml_2(toml).unwrap()), expected);
    assert_eq!(xccute::from_config(toml::from_str(toml).unwrap()).file_path, "out/s.sh");
    assert!(CommandChain::chain_from_toml("[script]").is_err());
}

#[test]
fn a_script_builder_s_lines_are_shell() {
    let script = ScriptBuilder::new("s.sh")
        .set_alias("ll", "ls -l")
        .set_export("A", "one two")
        .add_commands(vec![RawCommand("B=$A".into()), RawCommand("C=3".into())])
        .if_block("[ \"$B\" = 'one two' ]", |inner| inner.lines.push("exit $C".into()));
    assert_eq!(script.lines, ["alias ll='ls -l'", "export A=\"one two\"", "B=$A", "C=3", "if [ \"$B\" = 'one two' ]; then", "  exit $C", "fi"]);
    assert_eq!(script.run_as_script().unwrap().code(), Some(3));
}

/// A stage with everything a stage can say.
#[derive(Default)]
struct Stage {
    segment: Option<&'static str>,
    args: Vec<&'static str>,
    ok: Option<&'static [i32]>,
    forgives: Option<i32>,
}
impl ShellFragment for Stage {
    fn segment(&self) -> Option<&'static str> {
        self.segment
    }
    fn push_args(&self, out: &mut Vec<String>) {
        out.extend(self.args.iter().map(ToString::to_string));
    }
    fn ok_codes(&self) -> Option<&'static [i32]> {
        self.ok
    }
    fn handle_output(&self, output: &Output, _: &str) -> Option<Result<(), CommandError>> {
        (self.forgives.is_some() && output.status.code() == self.forgives).then_some(Ok(()))
    }
}

#[test]
fn the_last_stage_that_says_something_decides() {
    let command = |first: Stage, last: Stage| NestedCommand::new("sh").push_stage(Box::new(first)).push_stage(Box::new(last));
    let ends = |command: &NestedCommand| command.handle_output(&command.to_command().output().unwrap());
    let exit = |code| Stage { args: vec!["-c", code], ..Stage::default() };

    let words = command(Stage { segment: Some("a"), args: vec!["1"], ..Stage::default() }, Stage { segment: Some("b"), args: vec!["2"], ..Stage::default() });
    assert_eq!(words.build(), "sh a b 1 2", "the segments, then every stage's words");
    assert_eq!(words.to_command().get_args().collect::<Vec<_>>(), ["a", "b", "1", "2"]);

    let plain = command(exit("exit 5"), Stage::default());
    assert_eq!(plain.ok_codes(), [0]);
    assert!(matches!(ends(&plain), Err(CommandError::NonZeroExit { code: Some(5), .. })));
    assert!(ends(&command(exit("exit 0"), Stage::default())).is_ok());
    assert!(matches!(ends(&command(exit("kill -TERM $$"), Stage::default())), Err(CommandError::NonZeroExit { code: None, .. })));

    let named = command(Stage { ok: Some(&[1]), ..exit("exit 5") }, Stage { ok: Some(&[5]), ..Stage::default() });
    assert_eq!(named.ok_codes(), [5], "the last one wins");
    assert!(ends(&named).is_ok());
    assert!(ends(&command(exit("exit 5"), Stage { forgives: Some(5), ..Stage::default() })).is_ok());
}

struct Exit(&'static str);
impl ShellSubCommand for Exit {
    fn segments(&self) -> &'static [&'static str] {
        &["-c"]
    }
    fn args(&self) -> Vec<String> {
        vec![self.0.into()]
    }
    fn ok_codes(&self) -> &'static [i32] {
        &[0, 6]
    }
}

#[test]
fn a_hand_written_subcommand_is_accepted_by_its_own_codes() {
    let run = |line| {
        let command = ShellProgram::new("sh", Exit(line));
        command.handle_output(&command.to_command().output().unwrap())
    };
    assert!(run("exit 0").is_ok() && run("exit 6").is_ok());
    assert!(matches!(run("exit 7"), Err(CommandError::NonZeroExit { cmd, code: Some(7), .. }) if cmd == "sh -c exit 7"));
    assert!(matches!(run("kill -TERM $$"), Err(CommandError::NonZeroExit { code: None, .. })));
}

#[test]
fn a_stage_and_a_subcommand_that_say_nothing_say_nothing() {
    struct Silent;
    impl ShellFragment for Silent {
        fn push_args(&self, _: &mut Vec<String>) {}
    }
    let output = std::process::Command::new("false").output().unwrap();
    assert_eq!((Silent.segment(), Silent.ok_codes()), (None, None));
    assert!(Silent.handle_output(&output, "x").is_none());

    struct Plain;
    impl ShellSubCommand for Plain {
        fn segments(&self) -> &'static [&'static str] {
            &["a", "b"]
        }
        fn args(&self) -> Vec<String> {
            vec!["c d".into()]
        }
    }
    let command = ShellProgram::new("p", Plain);
    assert_eq!(ShellCommand::ok_codes(&command), [0]);
    assert_eq!(ShellCommand::ok_codes(&ShellProgram::new("p", Exit(""))), [0, 6]);
    assert_eq!(command.build(), "p a b c d");
}

/// A command whose text and process are what the test says.
struct Shown(&'static str, &'static [&'static str]);
impl ShellCommand for Shown {
    fn build(&self) -> String {
        self.0.into()
    }
    fn to_command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(self.1[0]);
        command.args(&self.1[1..]);
        command
    }
}

#[test]
fn only_a_shell_line_is_kept_as_the_text_it_shows() {
    let text = |shown: &'static str, words| xccute::CommandStep::new(Box::new(Shown(shown, words))).shell_text();
    assert_eq!(text("a | b", &["sh", "-c", "a | b"]), "a | b");
    assert_eq!(text("a | b", &["bash", "-c", "a | b"]), "bash -c 'a | b'");
    assert_eq!(text("a | b", &["sh", "-e", "a | b"]), "sh -e 'a | b'");
    assert_eq!(text("shown", &["sh", "-c", "a | b"]), "sh -c 'a | b'", "what runs, not what is shown");
    assert_eq!(text("a | b", &["sh", "-c", "a | b", "zero"]), "sh -c 'a | b' zero");
    assert_eq!(text("a", &["p", ""]), "p ''");
}

#[test]
fn a_preset_is_found_by_its_name() {
    use xccute::{CommandPreset, CommandRegistry};
    let mut registry = CommandRegistry::default();
    registry.register(CommandPreset { name: "a".into(), template: Box::new(|_| "echo a".into()), required_args: vec![] });
    registry.register(CommandPreset { name: "a".into(), template: Box::new(|_| "echo b".into()), required_args: vec!["x".into()] });
    let found = registry.get("a").expect("registered");
    assert_eq!(found.run(Default::default()), "echo b", "the later one of a name");
    assert_eq!(found.missing(&Default::default()), ["x"]);
    assert!(registry.get("b").is_none());
}

#[test]
fn both_ways_to_run_a_script_run_every_line_and_go_on_after_a_failure() {
    let dir = folder("script");
    let file = |name: &str| dir.join(name);
    let script = ScriptBuilder::new("unused").add_line("").add_line("  # touch no").add_line("exit 3").add_line(format!("touch {}", file("yes").display()));
    for run in [ScriptBuilder::run, ScriptBuilder::run_traditional] {
        run(&script).unwrap();
        std::fs::remove_file(file("yes")).expect("the line after the failure ran");
    }
}
