use crate::command_chain::CommandChain;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

/// Puts a whole file at `path`: a new file beside it, renamed over it, so nobody reads half a
/// snapshot and a write that fails leaves the old one. The permissions of a replaced file stay, and
/// so does a link at `path`: the file it leads to is replaced. What is no file (`/dev/stdout`, a
/// pipe) is written into. So is an old file that may be written in a directory that lets nothing be
/// put in its place. An old file that may not be written is refused, whatever its directory allows.
pub(crate) fn write_whole(path: &str, bytes: &[u8]) -> std::io::Result<()> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let path = behind_links(Path::new(path))?;
    let old = std::fs::symlink_metadata(&path).ok();
    if old.as_ref().is_some_and(|meta| !meta.is_file()) {
        return File::options().write(true).open(&path)?.write_all(bytes);
    }
    // the right to replace a file is its directory's; the right to change it is its own
    // closed again before the rename: a system may not replace a file that is open
    let open = || File::options().write(true).open(&path);
    let replaces = old.is_some();
    if replaces {
        open()?;
    }
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let beside = path.with_file_name(format!(".snapshot-{}-{count}", std::process::id()));
    let written = (|| {
        let mut file = File::options().write(true).create_new(true).open(&beside)?;
        // before the bytes: a snapshot nobody else may read is never readable under its other name
        if let Some(old) = old {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&beside, &path)
    })();
    let Err(error) = written else { return Ok(()) };
    let _ = std::fs::remove_file(&beside);
    if !replaces || error.kind() != std::io::ErrorKind::PermissionDenied {
        return Err(error);
    }
    let mut file = open()?;
    file.set_len(0)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// What a write to `path` would reach: `path`, or what the links there lead to. It may be missing.
fn behind_links(path: &Path) -> std::io::Result<PathBuf> {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&at) {
            Ok(found) if found.file_type().is_symlink() => {
                let to = std::fs::read_link(&at)?;
                // a relative link is read from its own directory
                at = at.parent().unwrap_or(Path::new("")).join(to);
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => return Ok(at),
        }
    }
    let text = format!("`{}` leads through too many links", path.display());
    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, text))
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CommandChainSnapshot {
    pub timestamp: DateTime<Utc>,
    // pub commands: Vec<String>,  // Serialized commands
    pub steps: Vec<String>,
    pub context: Option<String>,
    pub log_file: Option<String>,
    pub dry_run: bool,
    pub metadata: BTreeMap<String, String>,
    pub hash: String,
}

impl CommandChainSnapshot {
    pub fn new(executor: &CommandChain) -> Self {
        let steps = executor.steps.iter().map(|s| s.shell_text()).collect();
        let context = executor.context.clone();
        let log_file = executor.log_file.clone();
        let dry_run = executor.dry_run;
        let timestamp = Utc::now();

        let snapshot = CommandChainSnapshot {
            timestamp,
            steps,
            context,
            log_file,
            dry_run,
            metadata: BTreeMap::new(),
            hash: String::new(),
        };

        snapshot.with_hash()
    }

    /// The snapshot with its hash worked out: SHA-256 over its JSON with an
    /// empty hash.
    pub fn with_hash(mut self) -> Self {
        self.hash.clear();
        let json = serde_json::to_string(&self).unwrap();
        let hash = Sha256::digest(json.as_bytes());
        self.hash = format!("{:x}", hash);
        self
    }
    /// Writes the snapshot to `path` as JSON.
    ///
    /// It takes the place of an old file whole, by a rename: a reader or an interrupted save never
    /// has half of it, and another hard link to the old file keeps the old snapshot. Where the
    /// directory allows no new file and the old one may be written, it is written into the old file,
    /// and an interrupted save can leave a part. An old file that may not be written is
    /// `PermissionDenied`.
    pub fn save(&self, path: &str) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self).unwrap();
        write_whole(path, json.as_bytes())
    }

    /// The snapshot in the file at `path`; a file that does not hold one is
    /// `InvalidData`. The hash is not looked at: [`CommandChainSnapshot::verify`].
    pub fn load(path: &str) -> std::io::Result<Self> {
        let mut file = File::open(path)?;
        let mut contents = String::new();
        file.read_to_string(&mut contents)?;
        serde_json::from_str(&contents).map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    }

    /// Whether the hash is this snapshot's. It says the snapshot was not
    /// changed by accident: whoever changes it can hash it again, and only a
    /// signature ([`CommandChain::sign_snapshot`]) says who wrote it.
    pub fn verify(&self) -> bool {
        let cloned = self.clone();
        cloned.with_hash().hash == self.hash
    }
}
