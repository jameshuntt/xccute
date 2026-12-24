use std::collections::HashMap;

/// A template that renders a command line from named inputs.
pub type PresetTemplate = Box<dyn Fn(HashMap<String, String>) -> String + Send + Sync>;

pub struct CommandPreset {
    pub name: String,
    pub template: PresetTemplate,
    pub required_args: Vec<String>,
}

/// The name and what it needs; the template is a closure.
impl std::fmt::Debug for CommandPreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandPreset")
            .field("name", &self.name)
            .field("required_args", &self.required_args)
            .finish_non_exhaustive()
    }
}

impl CommandPreset {
    /// The names in `required_args` that `inputs` does not have.
    pub fn missing(&self, inputs: &HashMap<String, String>) -> Vec<&str> {
        self.required_args.iter().map(String::as_str).filter(|name| !inputs.contains_key(*name)).collect()
    }

    /// The template filled, when every required name is there; else the names
    /// that are not.
    ///
    /// ```
    /// use std::collections::HashMap;
    /// use xccute::preset::CommandPreset;
    ///
    /// let greet = CommandPreset {
    ///     name: "greet".into(),
    ///     template: Box::new(|inputs| format!("echo hello {}", inputs["who"])),
    ///     required_args: vec!["who".into()],
    /// };
    /// assert_eq!(greet.try_run(HashMap::new()), Err(vec!["who".to_string()]));
    /// assert_eq!(greet.try_run(HashMap::from([("who".into(), "you".into())])).unwrap(), "echo hello you");
    /// ```
    pub fn try_run(&self, inputs: HashMap<String, String>) -> Result<String, Vec<String>> {
        let missing: Vec<String> = self.missing(&inputs).into_iter().map(str::to_owned).collect();
        if missing.is_empty() {
            Ok(self.run(inputs))
        } else {
            Err(missing)
        }
    }

    /// The line the template makes of `inputs`. `required_args` is not looked
    /// at, and a value goes into the line as shell text:
    /// [`CommandPreset::try_run`] looks at the names.
    pub fn run(&self, inputs: HashMap<String, String>) -> String {
        (self.template)(inputs)
    }
}
