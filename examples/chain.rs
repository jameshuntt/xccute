//! A command built, printed, and two commands run in a chain.

use xccute::{fs::MkdirBuilder, CommandChain, CommandSpec, RawCommand, ShellCommand};

fn main() {
    println!(
        "{}",
        MkdirBuilder::new("target/demo")
            .parents()
            .mode("755")
            .build()
    );

    let chain = CommandChain::new()
        .then(CommandSpec::new("test").args(["a b", "=", "a b"]))
        .then(RawCommand("exit 3".to_string()));
    println!("{:?}", chain.snapshot().steps);

    // it stops at the first step that fails, and says how it ended
    println!("{}", chain.run().unwrap_err());
}
