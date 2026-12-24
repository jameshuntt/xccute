use ed25519_dalek::Signer;
use std::{collections::BTreeMap, fs};

use chrono::Utc;
use ed25519_dalek::{Signature, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::{
    ShellCommand,
    from_config,
    CommandChainSnapshot,
    CommandError,
    RawCommand,
    ScriptConfig
};

/// Called with the rendered command when a step fails.
pub type ErrorHandler = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub struct CommandChain {
    pub steps: Vec<CommandStep>,
    pub log_file: Option<String>,
    pub dry_run: bool,
    pub on_error: Option<ErrorHandler>,
    pub context: Option<String>,
}

impl CommandChain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn then<T: ShellCommand + 'static>(mut self, command: T) -> Self {
        self.steps.push(CommandStep::new(Box::new(command)));
        self
    }

    pub fn when<T: ShellCommand + 'static>(
        mut self,
        condition: bool,
        command: T,
    ) -> Self {
        if condition {
            self.steps.push(CommandStep::new(Box::new(command)));
        }
        self
    }

    pub fn and_then<F>(mut self, f: F) -> Self
    where
        F: FnOnce(&mut Self),
    {
        f(&mut self);
        self
    }

    /// The steps run in order, each as its own process ([`ShellCommand::to_command`])
    /// and each accepted by its own rule ([`ShellCommand::accept_status`]). The
    /// first that fails, or cannot be started, is the error, after `on_error`
    /// was called with its line; nothing after it runs. A dry run prints the
    /// lines and runs nothing.
    ///
    /// Each step is printed before it runs. The log file gets a line for each
    /// step that succeeded, not for the one that failed.
    pub fn run(&self) -> Result<(), CommandError> {
        for step in &self.steps {
            let cmd = step.command.build();
            println!("[EXEC] {}", cmd); // eventually support logging levels
            
            if self.dry_run {
                println!("[DRY RUN] {}", cmd);
                continue;
            }

            if let Some(ref ctx) = self.context {
                println!("\n# === {} ===", ctx);
            }

            // the command's own process: a shell line through `sh -c`, an argv
            // command by its argv, which no shell reads
            let result = step.command.to_command().status();

            match result {
                Ok(status) if step.command.accept_status(&status) => {}
                Ok(status) => {
                    if let Some(ref handler) = self.on_error {
                        handler(&cmd);
                    }
                    return Err(CommandError::ExitFailure(status.code()));
                }
                Err(e) => {
                    if let Some(ref handler) = self.on_error {
                        handler(&cmd);
                    }
                    return Err(CommandError::Io(e));
                }
            }

            if let Some(ref log_path) = self.log_file {
                use std::fs::OpenOptions;
                use std::io::Write;
            
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(log_path)?;
            
                writeln!(file, "[EXEC] {}", cmd)?;
            }            
        }
        Ok(())
    }

    pub fn log_to_file(mut self, path: impl Into<String>) -> Self {
        self.log_file = Some(path.into());
        self
    }

    pub fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    pub fn on_error<F>(mut self, f: F) -> Self
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.on_error = Some(Box::new(f));
        self
    }

    pub fn context(mut self, name: impl Into<String>) -> Self {
        self.context = Some(name.into());
        self
    }

    pub fn chain_from_toml(toml: &str) -> Result<CommandChain, Box<dyn std::error::Error>> {
        use crate::script_config::ScriptConfig;
        use crate::toml_loader::from_config;
    
        let config: ScriptConfig = toml::from_str(toml)?;
        let script_builder = from_config(config);
    
        let mut chain = CommandChain::new();
        for line in &script_builder.lines {
            if line.trim().is_empty() {
                continue;
            }
            chain = chain.then(crate::RawCommand(line.to_string()));
        }
    
        Ok(chain)
    }

    pub fn chain_from_toml_2(toml: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let config: ScriptConfig = toml::from_str(toml)?;
        let script_builder = from_config(config);

        let mut chain = Self::new();

        for line in &script_builder.lines {
            if line.trim().is_empty() {
                continue;
            }
            chain = chain.then(RawCommand(line.to_string()));
        }

        Ok(chain)
    }

    /// The chain as text, hashed: each step as a line of shell that runs the
    /// same words ([`CommandStep::shell_text`]). The codes a step accepts, a
    /// directory or variables it sets are not kept.
    pub fn snapshot(&self) -> CommandChainSnapshot {
        CommandChainSnapshot::new(self)
    }

    /// The chain a snapshot was taken of, each step a shell line, running for
    /// real when the chain did. The hash is not looked at:
    /// [`CommandChainSnapshot::verify`] first when the file may have changed.
    pub fn restore(snapshot: &CommandChainSnapshot) -> Self {
        let mut executor = CommandChain {
            steps: snapshot.steps.iter().map(|s| CommandStep::new(
            Box::new(RawCommand(s.clone())))
        ).collect(),
            ..CommandChain::default()
        };
        executor.context = snapshot.context.clone();
        executor.log_file = snapshot.log_file.clone();
        executor.dry_run = snapshot.dry_run;
        executor
    }

    /// The ed25519 signature of the file at `path`, by a 32-byte secret key.
    pub fn sign_snapshot(&self, private_key_bytes: &[u8], path: &str) -> Result<Signature, Box<dyn std::error::Error>> {
        let secret: &[u8; 32] = private_key_bytes
            .try_into()
            .map_err(|_| format!("a signing key is 32 bytes, this one is {}", private_key_bytes.len()))?;
        let key = SigningKey::from_bytes(secret);
        let data = std::fs::read_to_string(path)?;
        let signature = key.sign(data.as_bytes());
        Ok(signature)
    }
    

    /// Whether `signature` is `public_key_bytes`' signature of the file at
    /// `path`: the 64 bytes [`CommandChain::sign_snapshot`] gives, or their hex.
    /// A file that cannot be read, and a key or a signature that is not one,
    /// is `false`.
    pub fn verify_snapshot(path: &str, signature: &[u8], public_key_bytes: &[u8]) -> bool {
        let verified = || {
            let data = std::fs::read(path).ok()?;
            let key = VerifyingKey::from_bytes(public_key_bytes.try_into().ok()?).ok()?;
            let bytes: [u8; 64] = match signature.try_into() {
                Ok(bytes) => bytes,
                Err(_) => hex::decode(signature).ok()?.try_into().ok()?,
            };
            key.verify(&data, &Signature::from_bytes(&bytes)).ok()
        };
        verified().is_some()
    }

    /// The chain in the snapshot file at `path`, always as a dry run, whatever
    /// the snapshot says: set `dry_run` to run it. The hash is not looked at:
    /// [`CommandChainSnapshot::load`] and [`CommandChainSnapshot::verify`] do.
    pub fn load_snapshot(path: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let data = std::fs::read_to_string(path)?;
        let snapshot: CommandChainSnapshot = serde_json::from_str(&data)?;

        let mut executor = CommandChain::new()
            .dry_run();

        if let Some(context) = snapshot.context {
            executor = executor.context(context);
        }

        if let Some(log_file) = snapshot.log_file {
            executor = executor.log_to_file(log_file);
        }

        for cmd in snapshot.steps {
            executor = executor.then(RawCommand(cmd));
        }

        Ok(executor)
    }
}

impl CommandChain {
    pub fn save_snapshot2(&self, path: &str, metadata: BTreeMap<String, String>) -> Result<(), Box<dyn std::error::Error>> {
        // Prepare the list of command steps as strings
        let steps: Vec<String> = self.steps.iter().map(CommandStep::shell_text).collect();

        // Create the snapshot
        let mut snapshot = CommandChainSnapshot {
            timestamp: Utc::now(),
            steps,
            context: self.context.clone(),
            log_file: self.log_file.clone(),
            dry_run: self.dry_run,
            metadata,
            hash: String::new(),  // Temporary placeholder for hash
        };

        // Generate the hash
        snapshot.hash = Self::generate_snapshot_hash(&snapshot);

        // Serialize and save the snapshot
        let serialized = serde_json::to_string_pretty(&snapshot)?;
        fs::write(path, serialized)?;
        Ok(())
    }
    pub fn save_snapshot(&self, path: &str, metadata: BTreeMap<String, String>) -> Result<(), Box<dyn std::error::Error>> {
        let steps: Vec<String> = self.steps.iter().map(CommandStep::shell_text).collect();

        let mut snapshot = CommandChainSnapshot {
            timestamp: Utc::now(),
            steps,
            context: self.context.clone(),
            log_file: self.log_file.clone(),
            dry_run: self.dry_run,
            metadata,
            hash: String::new(),  // Temporary placeholder for hash
        };

        // Generate the hash
        snapshot.hash = Self::generate_snapshot_hash(&snapshot);

        // Serialize and save the snapshot
        let serialized = serde_json::to_string_pretty(&snapshot)?;
        fs::write(path, serialized)?;
        Ok(())
    }
    /// Generate a SHA-256 hash for the snapshot (excluding the hash field itself)
    fn generate_snapshot_hash(snapshot: &CommandChainSnapshot) -> String {
        // Create a clone without the hash to avoid self-referential hashing
        let mut clone = snapshot.clone();
        clone.hash.clear();

        // Serialize the snapshot (excluding the hash field)
        let json = serde_json::to_string(&clone).unwrap();
        let hash = Sha256::digest(json.as_bytes());
        format!("{:x}", hash)
    }
}
pub struct CommandStep {
    pub command: Box<dyn ShellCommand>,
}

impl CommandStep {
    pub fn new(command: Box<dyn ShellCommand>) -> Self {
        Self { command }
    }

    /// The step as a line a POSIX shell runs as the same words: a shell line as
    /// it is, an argv command with each word quoted where it needs it. A word
    /// that is not UTF-8 has its bytes replaced, since the text is UTF-8.
    pub fn shell_text(&self) -> String {
        let built = self.command.build();
        let process = self.command.to_command();
        let mut args = process.get_args();
        if process.get_program() == "sh" && args.next() == Some("-c".as_ref()) && args.next() == Some(built.as_ref()) && args.next().is_none() {
            return built;
        }
        std::iter::once(process.get_program())
            .chain(process.get_args())
            .map(|word| shell_word(&word.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(" ")
    }
}



/// `word` in single quotes when a shell would read it as anything but itself.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-+:,./@%".contains(&b));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

pub fn chain_from_toml(toml: &str) -> Result<CommandChain, Box<dyn std::error::Error>> {
    let config: ScriptConfig = toml::from_str(toml)?;
    let script = from_config(config);

    let mut chain = CommandChain::new().context("From TOML");

    for line in &script.lines {
        if line.trim().is_empty() {
            continue;
        }
        chain = chain.then(RawCommand(line.to_string()));
    }

    Ok(chain)
}





// last version
// use crate::{ShellCommand, CommandError, RawCommand, from_config, ScriptConfig};
// 
// pub struct CommandChain {
//     pub steps: Vec<CommandStep>,
//     pub log_file: Option<String>,
//     pub dry_run: bool,
//     pub on_error: Option<Box<dyn Fn(&str) + Send + Sync>>,
//     pub context: Option<String>,
// }
// 
// impl Default for CommandChain {
//     fn default() -> Self {
//         Self {
//             steps: vec![],
//             log_file: None,
//             dry_run: false,
//             on_error: None,
//             context: None,
//         }
//     }
// }
// 
// impl CommandChain {
//     pub fn new() -> Self {
//         Self::default()
//     }
// 
//     pub fn then<T: ShellCommand + 'static>(mut self, command: T) -> Self {
//         self.steps.push(CommandStep::new(Box::new(command)));
//         self
//     }
// 
//     pub fn when<T: ShellCommand + 'static>(mut self, condition: bool, command: T) -> Self {
//         if condition {
//             self.steps.push(CommandStep::new(Box::new(command)));
//         }
//         self
//     }
// 
//     pub fn and_then<F>(mut self, f: F) -> Self
//     where
//         F: FnOnce(&mut Self),
//     {
//         f(&mut self);
//         self
//     }
// 
//     pub fn log_to_file(mut self, path: impl Into<String>) -> Self {
//         self.log_file = Some(path.into());
//         self
//     }
// 
//     pub fn dry_run(mut self) -> Self {
//         self.dry_run = true;
//         self
//     }
// 
//     pub fn on_error<F>(mut self, f: F) -> Self
//     where
//         F: Fn(&str) + Send + Sync + 'static,
//     {
//         self.on_error = Some(Box::new(f));
//         self
//     }
// 
//     pub fn context(mut self, name: impl Into<String>) -> Self {
//         self.context = Some(name.into());
//         self
//     }
// 
//     pub fn run(&self) -> Result<(), CommandError> {
//         for step in &self.steps {
//             let cmd = step.command.build();
// 
//             if let Some(ref ctx) = self.context {
//                 println!("\n# === {} ===", ctx);
//             }
// 
//             println!("[EXEC] {}", cmd);
// 
//             if let Some(ref log_path) = self.log_file {
//                 use std::fs::OpenOptions;
//                 use std::io::Write;
// 
//                 let mut file = OpenOptions::new()
//                     .create(true)
//                     .append(true)
//                     .open(log_path)?;
// 
//                 writeln!(file, "[EXEC] {}", cmd)?;
//             }
// 
//             if self.dry_run {
//                 println!("[DRY RUN] {}", cmd);
//                 continue;
//             }
// 
//             let result = std::process::Command::new("sh")
//                 .arg("-c")
//                 .arg(&cmd)
//                 .status();
// 
//             match result {
//                 Ok(status) if status.success() => {}
//                 Ok(status) => {
//                     if let Some(ref handler) = self.on_error {
//                         handler(&cmd);
//                     }
//                     return Err(CommandError::ExitFailure(status.code()));
//                 }
//                 Err(e) => {
//                     if let Some(ref handler) = self.on_error {
//                         handler(&cmd);
//                     }
//                     return Err(CommandError::Io(e));
//                 }
//             }
//         }
//         Ok(())
//     }
// 
//     pub fn chain_from_toml(toml: &str) -> Result<Self, Box<dyn std::error::Error>> {
//         let config: ScriptConfig = toml::from_str(toml)?;
//         let script_builder = from_config(config);
// 
//         let mut chain = Self::new();
// 
//         for line in &script_builder.lines {
//             if line.trim().is_empty() {
//                 continue;
//             }
//             chain = chain.then(RawCommand(line.to_string()));
//         }
// 
//         Ok(chain)
//     }
// }
// 
// pub struct CommandStep {
//     pub command: Box<dyn ShellCommand>,
// }
// 
// impl CommandStep {
//     pub fn new(command: Box<dyn ShellCommand>) -> Self {
//         Self { command }
//     }
// }
// 






// original
// 
// use crate::{
//     ShellCommand,
//     CommandError
// };
// 
// pub struct CommandChain {
//     pub steps: Vec<CommandStep>,
// }
// 
// impl Default for CommandChain {
//     fn default() -> Self {
//         Self { steps: vec![] }
//     }
// }
// 
// impl CommandChain {
//     pub fn new() -> Self {
//         Self::default()
//     }
// 
//     pub fn then<T: ShellCommand + 'static>(mut self, command: T) -> Self {
//         self.steps.push(CommandStep::new(Box::new(command)));
//         self
//     }
// 
//     pub fn when<T: ShellCommand + 'static>(
//         mut self,
//         condition: bool,
//         command: T,
//     ) -> Self {
//         if condition {
//             self.steps.push(CommandStep::new(Box::new(command)));
//         }
//         self
//     }
// 
//     pub fn and_then<F>(mut self, f: F) -> Self
//     where
//         F: FnOnce(&mut Self),
//     {
//         f(&mut self);
//         self
//     }
// 
//     pub fn run(&self) -> Result<(), CommandError> {
//         for step in &self.steps {
//             let cmd = step.command.build();
//             println!("[EXEC] {}", cmd); // eventually support logging levels
// 
//             let result = std::process::Command::new("sh")
//                 .arg("-c")
//                 .arg(cmd)
//                 .status();
// 
//             match result {
//                 Ok(status) if status.success() => {}
//                 Ok(status) => return Err(CommandError::ExitFailure(status.code())),
//                 Err(e) => return Err(CommandError::Io(e)),
//             }
//         }
//         Ok(())
//     }
// }
// 
// pub struct CommandStep {
//     pub command: Box<dyn ShellCommand>,
// }
// 
// impl CommandStep {
//     pub fn new(command: Box<dyn ShellCommand>) -> Self {
//         Self { command }
//     }
// }
// 




// snapshot example
// fn main() {
//     let chain = CommandChain::new()
//         .then(EchoBuilder::new("Hello, world!"))
//         .log_to_file("execution.log");
// 
//     chain.save_snapshot("snapshot.json").unwrap();
// 
//     let loaded_chain = CommandChain::load_snapshot("snapshot.json").unwrap();
//     loaded_chain.run().unwrap();
// 
//     // Signing and verifying
//     let private_key = [0u8; 32]; // Replace with actual key
//     let signature = loaded_chain.sign_snapshot(&private_key, "snapshot.json").unwrap();
//     let public_key = [0u8; 32]; // Replace with actual key
// 
//     let is_valid = CommandChain::verify_snapshot("snapshot.json", &signature.to_bytes(), &public_key);
//     println!("Snapshot valid: {}", is_valid);
// }
// 