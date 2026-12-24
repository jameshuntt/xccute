use crate::ShellCommand;

pub struct Preset {
    pub name: String,
    pub description: Option<String>,
    pub commands: Vec<Box<dyn ShellCommand>>,
}

/// The name, the description and how many commands.
impl std::fmt::Debug for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preset")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("commands", &self.commands.len())
            .finish()
    }
}
