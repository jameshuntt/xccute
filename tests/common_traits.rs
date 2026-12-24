//! What the public types have in common with the sibling packages.

use xccute::preset::{CommandPreset, CommandRegistry, Preset};
use xccute::{CommandChain, CommandStep, NestedCommand, NestedRegistry};

#[test]
fn chains_and_presets_print_their_settings_and_no_command() {
    let mut chain = CommandChain::new();
    chain.context = Some("release".into());
    assert_eq!(
        format!("{chain:?}"),
        r#"CommandChain { steps: 0, log_file: None, dry_run: false, on_error: false, context: Some("release") }"#
    );
    let chain = chain.then(xccute::RawCommand("curl -H 'token: secret'".to_string()));
    let text = format!("{chain:?} {:?}", CommandStep::new(Box::new(xccute::RawCommand("curl -H 'token: secret'".to_string()))));
    assert!(text.contains("steps: 1") && text.ends_with("CommandStep { .. }") && !text.contains("secret"), "{text}");

    assert_eq!(format!("{:?}", NestedCommand::new("git")), r#"NestedCommand { program: "git", stages: 0 }"#);
    assert_eq!(format!("{:?}", NestedRegistry::new()), "NestedRegistry { programs: {} }");
    let mut registry = CommandRegistry::default();
    registry.register(CommandPreset { name: "greet".into(), template: Box::new(|_| String::new()), required_args: vec!["who".into()] });
    assert_eq!(
        format!("{registry:?}"),
        r#"CommandRegistry { presets: {"greet": CommandPreset { name: "greet", required_args: ["who"], .. }} }"#
    );
    let preset = Preset { name: "all".into(), description: None, commands: Vec::new() };
    assert_eq!(format!("{preset:?}"), r#"Preset { name: "all", description: None, commands: 0 }"#);
}
