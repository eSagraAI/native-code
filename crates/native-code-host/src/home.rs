//! Where the host keeps its data, and the private permissions it needs.
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
};

pub const DEFAULT_PORT: u16 = 3774;
const DIRECTORY: &str = ".native-code-host";
const LEGACY_DIRECTORY: &str = ".monocode-host";

#[derive(Clone, Debug)]
pub struct Home {
    pub root: PathBuf,
    /// Each Bot lives in `<bots>/<id>/workspace`.
    pub bots: PathBuf,
    /// Doubles as the MCP and CLI entry point agents reach their tools through.
    pub executable: PathBuf,
}

impl Home {
    pub fn open(root: Option<PathBuf>) -> Result<Self, String> {
        let user = user_home()?;
        let root = root.unwrap_or_else(|| user.join(DIRECTORY));
        private_dir(&root)?;
        Ok(Self {
            bots: user.join("Native Code").join("Bots"),
            executable: std::env::current_exe().map_err(|error| error.to_string())?,
            root,
        })
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("host.db")
    }
    pub fn attachments(&self) -> PathBuf {
        self.root.join("attachments")
    }
    pub fn running(&self) -> PathBuf {
        self.root.join("running.json")
    }
    pub fn log(&self) -> PathBuf {
        self.root.join("host.log")
    }
    /// Relay enrollment: machine id, token and the host's static X25519 key.
    pub fn relay(&self) -> PathBuf {
        self.root.join("relay.json")
    }
    /// The launcher the installer keeps pointing at the current version.
    pub fn launcher(&self) -> PathBuf {
        self.root.join("bin").join("native-code-host")
    }

    /// Held for the life of a serving host. The kernel releases it on a crash.
    pub fn own(&self) -> Result<File, String> {
        let file = private_file(&self.root.join("owner.lock"))?;
        file.try_lock()
            .map_err(|_| "A host already owns this data directory".to_owned())?;
        Ok(file)
    }

    /// Files left by the project this host descends from, when they are the
    /// only ones on the machine.
    pub fn legacy_database(&self) -> Option<PathBuf> {
        let legacy = user_home().ok()?.join(LEGACY_DIRECTORY).join("host.db");
        (self.root.ends_with(DIRECTORY) && legacy.is_file()).then_some(legacy)
    }
}

pub fn user_home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "This account has no home directory".into())
}

pub fn private_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|error| format!("Cannot create {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("Cannot protect {}: {error}", path.display()))?;
    }
    Ok(())
}

pub fn private_file(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))
}

/// Replaces a private file in one step, so a reader never sees half of it.
pub fn write_private(path: &Path, contents: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let mut file = private_file(&temporary)?;
    std::io::Write::write_all(&mut file, contents).map_err(|error| error.to_string())?;
    drop(file);
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}
