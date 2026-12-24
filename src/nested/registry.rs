use serde::de::DeserializeOwned;

use std::collections::HashMap;
use std::fmt;

use crate::nested::command::NestedCommand;
use crate::nested::fragment::ShellFragment;

#[derive(Debug)]
pub enum ConfigError {
    /// A key the config has to have (`program`) is not there.
    MissingStage { key: String },
    /// The program (`program:git`) or a stage of it (`git:remote.add`) was
    /// never registered.
    UnknownStage { key: String },
    /// A value is not of the type it has to be.
    Toml(toml::de::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingStage { key } => write!(f, "the config has no `{key}`"),
            Self::UnknownStage { key } => write!(f, "`{key}` is not registered"),
            // the TOML reader ends its text with line ends
            Self::Toml(error) => write!(f, "the config cannot be read: {}", error.to_string().trim_end()),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Toml(error) => Some(error),
            Self::MissingStage { .. } | Self::UnknownStage { .. } => None,
        }
    }
}

impl From<toml::de::Error> for ConfigError {
    fn from(e: toml::de::Error) -> Self { Self::Toml(e) }
}

pub trait DynStageFactory: Send + Sync {
    fn build(&self, value: &toml::Value) -> Result<Box<dyn ShellFragment>, ConfigError>;
}

pub struct StageFactory<T> {
    _phantom: std::marker::PhantomData<T>,
}

/// The stage it makes.
impl<T> std::fmt::Debug for StageFactory<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StageFactory<{}>", std::any::type_name::<T>())
    }
}

impl<T> Default for StageFactory<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> StageFactory<T> {
    pub fn new() -> Self {
        Self { _phantom: std::marker::PhantomData }
    }
}

impl<T> DynStageFactory for StageFactory<T>
where
    T: StageDecl,
{
    fn build(&self, value: &toml::Value) -> Result<Box<dyn ShellFragment>, ConfigError> {
        let cfg: T::Config = value.clone().try_into()?; // uses serde via toml
        Ok(T::build(cfg))
    }
}

/// “Declaration” for a stage builder.
/// Each stage can live in its own module/crate and just implement this.
pub trait StageDecl: Send + Sync + 'static {
    type Config: DeserializeOwned;
    fn build(cfg: Self::Config) -> Box<dyn ShellFragment>;
}

pub struct NestedRegistry {
    // program -> stage_key -> factory
    programs: HashMap<String, HashMap<String, Box<dyn DynStageFactory>>>,
}

/// The keys registered, by program, in order.
impl std::fmt::Debug for NestedRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let programs: std::collections::BTreeMap<_, std::collections::BTreeSet<_>> =
            self.programs.iter().map(|(program, stages)| (program, stages.keys().collect())).collect();
        f.debug_struct("NestedRegistry").field("programs", &programs).finish()
    }
}

impl Default for NestedRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl NestedRegistry {
    pub fn new() -> Self {
        Self { programs: HashMap::new() }
    }

    /// Register a stage factory under:
    /// - program: "git"
    /// - key: "program", "remote", "remote.add"
    pub fn register_stage<D: StageDecl>(
        &mut self,
        program: impl Into<String>,
        key: impl Into<String>,
    ) -> &mut Self {
        let program = program.into();
        let key = key.into();

        self.programs
            .entry(program)
            .or_default()
            .insert(key, Box::new(StageFactory::<D>::new()));

        self
    }

    /// The command a config names. A stage without a table of its own gets an
    /// empty one; a table for a stage that is not on the path is not read.
    ///
    /// `[stages.remote.add]` lies inside `[stages.remote]`, so a `remote` stage
    /// that refuses unknown fields wants `[stages."remote.add"]` instead.
    pub fn build_from_toml(&self, cfg: &toml::Value) -> Result<NestedCommand, ConfigError> {
        // expected shape:
        // program = "git"
        // path = ["remote","add"]
        // stages = { program = {...}, remote = {...}, remote.add = {...} }

        let not_text = |what: String, value: &toml::Value| {
            ConfigError::Toml(serde::de::Error::custom(format!("{what} is not a string but of type {}", value.type_str())))
        };

        let program = match cfg.get("program") {
            None => return Err(ConfigError::MissingStage { key: "program".into() }),
            Some(value) => value.as_str().ok_or_else(|| not_text("program".into(), value))?.to_string(),
        };

        let path: Vec<String> = match cfg.get("path") {
            None => Vec::new(),
            Some(toml::Value::Array(words)) => words
                .iter()
                .enumerate()
                .map(|(at, word)| word.as_str().map(str::to_owned).ok_or_else(|| not_text(format!("path[{at}]"), word)))
                .collect::<Result<_, _>>()?,
            Some(value) => return Err(ConfigError::Toml(serde::de::Error::custom(format!("path is not an array but of type {}", value.type_str())))),
        };

        let stages = cfg.get("stages").cloned().unwrap_or_else(|| toml::Value::Table(Default::default()));

        let prog_map = self
            .programs
            .get(&program)
            .ok_or_else(|| ConfigError::UnknownStage { key: format!("program:{program}") })?;

        // a stage's table: `"remote.add"` as one key, or `remote.add` as TOML
        // reads it, a table in a table
        let stage_value = |k: &str| -> toml::Value {
            stages
                .get(k)
                .or_else(|| k.split('.').try_fold(&stages, |table, word| table.get(word)))
                .cloned()
                .unwrap_or_else(|| toml::Value::Table(Default::default()))
        };

        let mut cmd = NestedCommand::new(program.clone());

        // stage "program" is optional, but common
        if let Some(factory) = prog_map.get("program") {
            let v = stage_value("program");
            cmd = cmd.push_stage(factory.build(&v)?);
        }

        // Build prefix chain: "remote", "remote.add", ...
        let mut prefix = Vec::<String>::new();
        for seg in &path {
            prefix.push(seg.clone());
            let key = prefix.join(".");

            let factory = prog_map
                .get(&key)
                .ok_or_else(|| ConfigError::UnknownStage { key: format!("{program}:{key}") })?;

            let v = stage_value(&key);
            cmd = cmd.push_stage(factory.build(&v)?);
        }

        Ok(cmd)
    }
}
