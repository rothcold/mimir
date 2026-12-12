//! Append-only record of deleted accounts, kept outside the data directory and its backups.
//! A restore from an older backup must not bring back an account listed here.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use uuid::Uuid;

pub struct DeletionLedger {
    file: File,
}

pub struct OpenedLedger {
    pub ledger: DeletionLedger,
    pub accounts: Vec<Uuid>,
    /// The file did not exist. Deletions made before this point cannot be enforced.
    pub created: bool,
}

impl DeletionLedger {
    /// `data_dir` is the Host data directory; the ledger must not be inside it.
    pub fn open(path: &Path, data_dir: &Path, allow_create: bool) -> io::Result<OpenedLedger> {
        let invalid = |message: &str| io::Error::other(format!("Deletion ledger: {message}"));
        if !path.is_absolute() {
            return Err(invalid("use an absolute path"));
        }
        let parent = path
            .parent()
            .ok_or_else(|| invalid("use a file path"))?
            .canonicalize()?;
        if parent.starts_with(data_dir.canonicalize()?) {
            return Err(invalid("keep it outside the Host data directory"));
        }
        let created = match fs::symlink_metadata(path) {
            Ok(_) => false,
            Err(err) if err.kind() == io::ErrorKind::NotFound => true,
            Err(err) => return Err(err),
        };
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(allow_create)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.permissions().mode() & 0o077 != 0
        {
            return Err(invalid(
                "use a private regular file owned by the service user",
            ));
        }
        if created {
            File::open(&parent)?.sync_all()?;
        }
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(invalid("the last line is incomplete; inspect the file"));
        }
        let accounts = text
            .lines()
            .map(|line| {
                Uuid::try_parse(line)
                    .ok()
                    .filter(|_| line.len() == 32)
                    .ok_or_else(|| invalid("found a line that is not an account ID"))
            })
            .collect::<io::Result<_>>()?;
        Ok(OpenedLedger {
            ledger: Self { file },
            accounts,
            created,
        })
    }

    /// Durable before return. Call before the deletion commits.
    pub fn record(&mut self, account: Uuid) -> io::Result<()> {
        self.file
            .write_all(format!("{}\n", account.simple()).as_bytes())?;
        self.file.sync_data()
    }
}
