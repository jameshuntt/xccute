use crate::ShellCommand;
use std::fs::{OpenOptions, read_to_string};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, ExitStatus};

#[derive(Debug, Default, Clone)]
pub struct ScriptBuilder {
    pub file_path: String,
    pub lines: Vec<String>,
    pub dedupe: bool,
    pub prepend: bool,
}

impl ScriptBuilder {
    pub fn new(file_path: impl Into<String>) -> Self {
        Self {
            file_path: file_path.into(),
            ..Default::default()
        }
    }

    pub fn add_line(mut self, line: impl Into<String>) -> Self {
        self.lines.push(line.into());
        self
    }

    pub fn add_command<T: ShellCommand>(mut self, command: T) -> Self {
        self.lines.push(command.build());
        self
    }

    /// `alias NAME='COMMAND'`: a single quote in `command` is the caller's to
    /// escape.
    pub fn set_alias(mut self, name: impl Into<String>, command: impl Into<String>) -> Self {
        self.lines.push(format!("alias {}='{}'", name.into(), command.into()));
        self
    }

    /// `export KEY="VALUE"`: `$`, backquotes and double quotes in `value` are
    /// shell syntax.
    pub fn set_export(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.lines.push(format!("export {}=\"{}\"", key.into(), value.into()));
        self
    }

    /// A line the file has already, or that was added before, is not added. It
    /// compares single lines, so it is for lines that stand alone: the second
    /// `fi` of two [`ScriptBuilder::if_block`]s would be left out.
    pub fn dedupe_lines(mut self) -> Self {
        self.dedupe = true;
        self
    }

    pub fn prepend(mut self) -> Self {
        self.prepend = true;
        self
    }

    /// Adds the lines to the file at `file_path`, after what it holds (before
    /// it with [`ScriptBuilder::prepend`]), an empty line between; a file that
    /// is not there is made. The file is written in place: a write that fails
    /// part way leaves it cut short.
    pub fn write(&self) -> io::Result<()> {
        let path = Path::new(&self.file_path);
        let existing = if path.exists() {
            read_to_string(path)?
        } else {
            String::new()
        };

        let old_lines: Vec<String> = existing.lines().map(str::to_owned).collect();
        let mut new_lines = self.lines.clone();
        if self.dedupe {
            // only what is added is looked at: the file's own lines stay, a
            // second `fi` among them
            let mut seen: std::collections::HashSet<String> = old_lines.iter().cloned().collect();
            new_lines.retain(|line| seen.insert(line.clone()));
        }

        // an empty line between the two, when there are two
        let between = (!old_lines.is_empty() && !new_lines.is_empty()).then(String::new);
        let (first, second) = if self.prepend { (new_lines, old_lines) } else { (old_lines, new_lines) };
        let final_lines: Vec<String> = first.into_iter().chain(between).chain(second).collect();

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)?;

        for line in &final_lines {
            writeln!(file, "{}", line)?;
        }

        Ok(())
    }

    pub fn add_commands<T: ShellCommand>(mut self, cmds: Vec<T>) -> Self {
        for cmd in cmds {
            self.lines.push(cmd.build());
        }
        self
    }

    pub fn add_commented_command<T: ShellCommand>(
        mut self,
        command: T,
        comment: impl Into<String>
    ) -> Self {
        let line = format!("{}  # {}", command.build(), comment.into().replace(['\n', '\r'], " "));
        self.lines.push(line);
        self
    }

    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        // each line of the comment is one
        self.lines.push(format!("# {}", comment.into().replace(['\n', '\r'], "\n# ")));
        self
    }
    
    pub fn section(mut self, title: impl Into<String>) -> Self {
        self.lines.push(String::new());
        self.lines.push(format!("# ===== {} =====", title.into().replace(['\n', '\r'], " ")));
        self.lines.push(String::new());
        self
    }

    pub fn if_block<F>(mut self, condition: impl Into<String>, inner: F) -> Self
    where
        F: FnOnce(&mut ScriptBuilder),
    {
        self.lines.push(format!("if {}; then", condition.into()));
        let mut inner_builder = ScriptBuilder::default();
        inner(&mut inner_builder);
        for line in inner_builder.lines {
            self.lines.push(format!("  {}", line));
        }
        self.lines.push("fi".into());
        self
    }
    
    /// The same as [`ScriptBuilder::run`].
    pub fn run_traditional(&self) -> io::Result<()> {
        for line in &self.lines {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let status = Command::new("sh")
                .arg("-c")
                .arg(line)
                .status()?;
            if !status.success() {
                eprintln!("Command failed: {}", line);
            }
        }
        Ok(())
    }
    
    /// Each line that is not empty or a comment run by a shell of its own
    /// (`sh -c LINE`): a `cd` or an `export` does not reach the next line, and
    /// an [`ScriptBuilder::if_block`] is several lines and does not run this
    /// way. A line that fails is printed to stderr, the rest still run, and the
    /// answer is `Ok`. [`ScriptBuilder::run_as_script`] runs the lines as the
    /// one script they are.
    pub fn run(&self) -> io::Result<()> {
        for line in &self.lines {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue; // skip empty lines and comments
            }
    
            let status = Command::new("sh")
                .arg("-c")
                .arg(trimmed)
                .status()?;
    
            if !status.success() {
                eprintln!("Command failed: {}", trimmed);
            }
        }
        Ok(())
    }

    /// The lines run as one script by one `sh`: a `cd` holds for the lines
    /// after it, a block is a block, and the answer is how the script ended,
    /// the status of its last line unless a line says `set -e` or `exit`.
    ///
    /// ```
    /// use xccute::ScriptBuilder;
    ///
    /// let script = ScriptBuilder::new("unused")
    ///     .add_line("cd /")
    ///     .if_block("[ \"$PWD\" = / ]", |b| b.lines.push("exit 7".into()));
    /// assert_eq!(script.run_as_script().unwrap().code(), Some(7));
    /// ```
    pub fn run_as_script(&self) -> io::Result<ExitStatus> {
        Command::new("sh").arg("-c").arg(self.lines.join("\n")).status()
    }
}


