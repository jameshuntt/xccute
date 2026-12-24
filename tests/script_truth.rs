//! A script builder writes and runs the lines it was given, and leaves a file's own lines alone.
#![cfg(unix)]

use std::path::PathBuf;

use xccute::nested::{ConfigError, NestedRegistry, ShellFragment, StageDecl};
use xccute::{ScriptBuilder, ScriptConfig, ShellCommand};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xccute-script-truth-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn what_a_file_held_stays_byte_for_byte() {
    let file = folder("held").join("profile");
    for held in ["a\r\nb\r\n", "a\r\nb", "a\n\n\n", "\n", "a\rb\n", "a\n\u{202e}b\u{0}\n"] {
        let ended = if held.ends_with('\n') { held.to_owned() } else { format!("{held}\n") };
        let add = || ScriptBuilder::new(file.display().to_string()).add_line("new");
        let written = |builder: ScriptBuilder| {
            std::fs::write(&file, held).unwrap();
            builder.write().unwrap();
            std::fs::read_to_string(&file).unwrap()
        };
        assert_eq!(written(add()), format!("{ended}\nnew\n"), "{held:?}");
        assert_eq!(written(add().prepend()), format!("new\n\n{ended}"), "{held:?}");
        assert_eq!(written(ScriptBuilder::new(file.display().to_string())), ended, "{held:?}");
        // a line the file has, whatever ends it there, is not added again
        if held.starts_with("a\r\n") {
            assert_eq!(written(ScriptBuilder::new(file.display().to_string()).add_line("a").dedupe_lines()), ended, "{held:?}");
        }
    }
    // bytes that are not text are refused, and stay
    std::fs::write(&file, b"\xff\n").unwrap();
    assert!(ScriptBuilder::new(file.display().to_string()).add_line("new").write().is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"\xff\n");
}

#[test]
fn a_line_runs_as_it_is_written() {
    let dir = folder("runs");
    let out = |name: &str| dir.join(name).display().to_string();
    ScriptBuilder::new("unused")
        .add_line(format!("for x in 1 2; do echo \"<$x>\"; done > {}", out("loop")))
        .add_line(format!("printf '%s' \"a\\\\b\" > {}", out("quotes")))
        .comment("not run")
        .run()
        .unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("loop")).unwrap(), "<1>\n<2>\n");
    assert_eq!(std::fs::read_to_string(dir.join("quotes")).unwrap(), "a\\b");
}

#[test]
fn a_new_script_starts_at_its_first_line() {
    let file = folder("new").join("s.sh");
    ScriptBuilder::new(file.display().to_string()).add_line("#!/bin/sh").add_line("true").write().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "#!/bin/sh\ntrue\n");
}

#[test]
fn dedupe_leaves_the_file_s_own_lines_alone_and_adds_nothing_twice() {
    let file = folder("dedupe").join("rc");
    let own = "if a; then\n  b\nfi\n\nif c; then\n  b\nfi\n";
    std::fs::write(&file, own).unwrap();
    let add = || ScriptBuilder::new(file.display().to_string()).add_line("export A=1").add_line("export A=1").dedupe_lines();
    add().write().unwrap();
    let once = format!("{own}\nexport A=1\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), once);
    add().write().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), once, "written again, nothing is added");

    std::fs::write(&file, own).unwrap();
    add().prepend().write().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("export A=1\n\n{own}"));
}

#[test]
fn a_comment_of_two_lines_is_two_comments() {
    let dir = folder("comment");
    let pwned = dir.join("pwned").display().to_string();
    let script = ScriptBuilder::new(dir.join("s.sh").display().to_string())
        .comment(format!("one\ntouch {pwned}"))
        .section(format!("two\ntouch {pwned}"))
        .add_commented_command(xccute::RawCommand("true".into()), format!("three\ntouch {pwned}"));
    script.write().unwrap();
    assert!(std::process::Command::new("sh").arg(dir.join("s.sh")).status().unwrap().success());
    assert!(!dir.join("pwned").exists(), "{}", std::fs::read_to_string(dir.join("s.sh")).unwrap());
}

#[test]
fn every_script_config_in_the_package_is_one() {
    let mut read = 0;
    for entry in std::fs::read_dir("script_configs").unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let config: ScriptConfig = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // and what it makes is shell
        let script = xccute::from_config(config).lines.join("\n");
        let out = std::process::Command::new("sh").arg("-n").arg("-c").arg(&script).output().unwrap();
        assert!(out.status.success(), "{}: {}", path.display(), String::from_utf8_lossy(&out.stderr));
        read += 1;
    }
    assert_eq!(read, 2);
}

struct Stage(&'static str, Vec<String>);
impl ShellFragment for Stage {
    fn segment(&self) -> Option<&'static str> {
        Some(self.0)
    }
    fn push_args(&self, out: &mut Vec<String>) {
        out.extend(self.1.iter().cloned());
    }
}
struct Remote;
impl StageDecl for Remote {
    type Config = toml::Table;
    fn build(_: toml::Table) -> Box<dyn ShellFragment> {
        Box::new(Stage("remote", vec![]))
    }
}
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct AddConfig {
    name: String,
}
struct Add;
impl StageDecl for Add {
    type Config = AddConfig;
    fn build(config: AddConfig) -> Box<dyn ShellFragment> {
        Box::new(Stage("add", vec![config.name]))
    }
}

fn registry() -> NestedRegistry {
    let mut registry = NestedRegistry::new();
    registry.register_stage::<Remote>("git", "remote").register_stage::<Add>("git", "remote.add");
    registry
}

fn nested(config: &str) -> Result<String, ConfigError> {
    registry().build_from_toml(&toml::from_str(config).unwrap()).map(|command| command.build())
}

#[test]
fn a_nested_stage_is_read_as_toml_writes_it() {
    let head = "program = 'git'\npath = ['remote', 'add']\n";
    for stages in ["stages = { remote.add = { name = 'origin' } }", "[stages.remote.add]\nname = 'origin'", "[stages.'remote.add']\nname = 'origin'"] {
        assert_eq!(nested(&format!("{head}{stages}")).unwrap(), "git remote add origin", "{stages}");
    }
}

#[test]
fn a_path_word_that_is_no_text_is_refused() {
    assert!(nested("program = 'git'\npath = ['remote', 3]").is_err(), "the 3 was left out");
    assert!(nested("program = 'git'\npath = 'remote'").is_err(), "the whole path was left out");
    assert!(nested("path = ['remote']").is_err());
    assert!(matches!(nested("program = 'git'\npath = ['typo']"), Err(ConfigError::UnknownStage { key }) if key == "git:typo"));
}

#[test]
fn a_config_that_is_refused_says_why() {
    use std::error::Error;
    let said = |config| nested(config).unwrap_err().to_string();
    assert_eq!(said("path = ['remote']"), "the config has no `program`");
    assert_eq!(said("program = 'git'\npath = ['typo']"), "`git:typo` is not registered");
    assert_eq!(said("program = 'svn'"), "`program:svn` is not registered");
    let number = nested("program = 'git'\npath = ['remote', 3]").unwrap_err();
    assert!(number.to_string().contains("path[1] is not a string but of type integer"), "{number}");
    assert!(number.source().is_some_and(|e| e.is::<toml::de::Error>()));
}
