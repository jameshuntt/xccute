//! The contracts this crate keeps, declared: each line `contract_tests!` is one test per law.
use std::collections::BTreeMap;
use std::path::PathBuf;

use test_spec_contract::contract_tests;
use test_spec_contract::digest::{text, DigestFraming};
use test_spec_contract::error_system::ErrorSystem;
use test_spec_contract::file_writer::{FileWriter, Place};
use test_spec_contract::parser::TextParser;
use test_spec_contract::round_trip::RoundTrip;
use test_spec_contract::total_function::TotalFunction;
use xccute::{CommandChain, CommandChainSnapshot, ConfigError, RawCommand};

fn chain(step: &str, context: &str) -> CommandChain {
    CommandChain::new()
        .then(RawCommand(step.into()))
        .context(context)
}

/// A snapshot saved and loaded: whatever its steps hold, and with a hash that is still its own.
struct Snapshot;

impl RoundTrip for Snapshot {
    type Value = CommandChainSnapshot;
    type Repr = String;

    fn values() -> Vec<CommandChainSnapshot> {
        test_spec_contract::edge::texts()
            .iter()
            .map(|text| chain(text, text).snapshot())
            .collect()
    }
    fn encode(value: &CommandChainSnapshot) -> Result<String, String> {
        let folder = test_spec_contract::scratch::Scratch::new("snapshot").unwrap();
        let file = folder.join("chain.json");
        value
            .save(file.to_str().unwrap())
            .map_err(|error| error.to_string())?;
        std::fs::read_to_string(file).map_err(|error| error.to_string())
    }
    fn decode(repr: &String) -> Result<CommandChainSnapshot, String> {
        let folder = test_spec_contract::scratch::Scratch::new("snapshot").unwrap();
        let file = folder.join("chain.json");
        std::fs::write(&file, repr).unwrap();
        let read = CommandChainSnapshot::load(file.to_str().unwrap()).map_err(|e| e.to_string())?;
        if !read.verify() {
            return Err("the hash is not its own".into());
        }
        Ok(read)
    }
    fn same(a: &CommandChainSnapshot, b: &CommandChainSnapshot) -> bool {
        format!("{a:?}") == format!("{b:?}")
    }
}

contract_tests!(round_trip_stable: snapshot = Snapshot);

/// The hash of a snapshot covers every part of it.
struct Hash;

impl DigestFraming for Hash {
    const FIELDS: &'static [&'static str] = &["step", "context", "log_file", "key", "value"];

    fn plain() -> Vec<Vec<u8>> {
        ["ls", "c", "log.txt", "k", "v"]
            .map(|part| part.as_bytes().to_vec())
            .to_vec()
    }
    fn digest(fields: &[Vec<u8>]) -> Option<String> {
        // one time for all: it is hashed too
        static FIRST: std::sync::OnceLock<CommandChainSnapshot> = std::sync::OnceLock::new();
        let mut snapshot = FIRST.get_or_init(|| chain("ls", "c").snapshot()).clone();
        snapshot.steps = vec![text(&fields[0])?, "end".into()];
        snapshot.context = Some(text(&fields[1])?);
        snapshot.log_file = Some(text(&fields[2])?);
        snapshot.metadata = BTreeMap::from([(text(&fields[3])?, text(&fields[4])?)]);
        Some(snapshot.with_hash().hash)
    }
}

contract_tests!(digest_framing: hash = Hash);

/// A snapshot at a path of the caller's. What is saved is a snapshot whose context is the content.
struct Save;

impl FileWriter for Save {
    const WHOLE_PATH: bool = true;

    fn write(place: Place<'_>, name: &str, bytes: &[u8]) -> Result<(), String> {
        let content = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let path = place.dir.join(name);
        chain("ls", content)
            .snapshot()
            .save(path.to_str().unwrap())
            .map_err(|error| error.to_string())
    }
    fn read_back(place: Place<'_>, name: &str) -> std::io::Result<Vec<u8>> {
        let path: PathBuf = place.dir.join(name);
        let read = CommandChainSnapshot::load(path.to_str().unwrap())?;
        Ok(read.context.unwrap_or_default().into_bytes())
    }
    fn exempt() -> test_spec_contract::Exempt {
        &[(
            "does_not_write_through_a_link",
            "the caller names the file: a link stays and the file it leads to is replaced",
        )]
    }
}

contract_tests!(file_writer: save = Save);

/// The last file of a chain of links is replaced whole; every link stays.
#[cfg(unix)]
#[test]
fn a_link_at_the_path_stays_and_its_file_is_replaced() {
    use std::os::unix::fs::symlink;
    let folder = test_spec_contract::scratch::Scratch::new("links").unwrap();
    std::fs::create_dir(folder.join("far")).unwrap();
    symlink("far/next", folder.join("snap.json")).unwrap();
    symlink("held.json", folder.join("far/next")).unwrap();
    let save = |context: &str| {
        let path = folder.join("snap.json");
        chain("ls", context).snapshot().save(path.to_str().unwrap())
    };
    // first the file is missing, then it is there
    for context in ["one", "two"] {
        save(context).unwrap();
        let held = folder.join("far/held.json");
        assert!(std::fs::symlink_metadata(&held).unwrap().is_file());
        let read = CommandChainSnapshot::load(held.to_str().unwrap()).unwrap();
        assert_eq!(read.context.as_deref(), Some(context));
        for link in ["snap.json", "far/next"] {
            let link = std::fs::symlink_metadata(folder.join(link)).unwrap();
            assert!(link.file_type().is_symlink());
        }
    }
    assert_eq!(std::fs::read_dir(folder.join("far")).unwrap().count(), 2);
    symlink("circle", folder.join("circle")).unwrap();
    let circle = folder.join("circle");
    chain("ls", "")
        .snapshot()
        .save(circle.to_str().unwrap())
        .unwrap_err();
}

/// A chain from a configuration.
struct Config;

impl TextParser for Config {
    type Value = Vec<String>;
    type Error = Box<dyn std::error::Error>;

    fn parse(text: &str) -> Result<Vec<String>, Self::Error> {
        Ok(CommandChain::chain_from_toml(text)?.snapshot().steps)
    }
    fn words() -> Vec<&'static str> {
        vec![
            "[[section]]\n",
            "type = \"line\"\n",
            "=",
            "\"",
            "[",
            "]",
            "a",
        ]
    }
    fn valid() -> Vec<&'static str> {
        vec![
            "[script]\npath = \"a.sh\"\n[[section]]\ntitle = \"t\"\ncommands = [\n  { type = \"line\", value = \"ls\" }\n]\n",
        ]
    }
    fn invalid() -> Vec<&'static str> {
        vec!["a", "=", "[commands", "commands = 1"]
    }
    fn nested() -> Vec<(&'static str, &'static str, &'static str)> {
        vec![("a = [", "", "]"), ("a = {b = ", "1", "}")]
    }
    fn exempt() -> test_spec_contract::Exempt {
        &[(
            "errors_are_short_and_say_something",
            "the error is the TOML reader's own, given as it is, and shows the line it is about",
        )]
    }
}

contract_tests!(text_parser: config = Config);

struct ConfigErrors;

impl ErrorSystem for ConfigErrors {
    type Error = ConfigError;
    const VARIANTS: Option<usize> = Some(3);

    fn samples() -> Vec<ConfigError> {
        vec![
            ConfigError::MissingStage {
                key: "program".into(),
            },
            ConfigError::UnknownStage {
                key: "git:remote.add".into(),
            },
        ]
    }
    fn wrapping() -> Vec<ConfigError> {
        vec![toml::from_str::<toml::Value>("a =").unwrap_err().into()]
    }
    fn about() -> Vec<(ConfigError, Vec<&'static str>)> {
        Self::samples()
            .into_iter()
            .zip([vec!["`program`"], vec!["`git:remote.add`"]])
            .collect()
    }
}

contract_tests!(error_system: config_errors = ConfigErrors);

/// A wait as a line says it, whatever its length.
struct HowLong;

impl TotalFunction for HowLong {
    const ARGS: &'static [&'static str] = &["secs", "nanos"];

    fn call(args: &[u64]) -> Result<String, String> {
        let nanos = (args[1] % 1_000_000_000) as u32;
        Ok(xccute::hold::how_long(std::time::Duration::new(
            args[0], nanos,
        )))
    }
    fn model(args: &[u64]) -> Option<Result<String, ()>> {
        let nanos = u128::from(args[1] % 1_000_000_000);
        Some(Ok(if nanos == 0 {
            format!("{} s", args[0])
        } else {
            format!("{} ms", u128::from(args[0]) * 1000 + nanos / 1_000_000)
        }))
    }
}

contract_tests!(total_function: how_long = HowLong);
