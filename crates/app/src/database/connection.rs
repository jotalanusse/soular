use std::fs::{self, File, OpenOptions};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use diesel::connection::SimpleConnection as _;
use diesel::prelude::*;
use diesel::sql_types::Text;
use directories::ProjectDirs;
use tempfile::NamedTempFile;

use super::{DatabaseError, Result, migrations, timing};

pub(super) const FILE_NAME: &str = "soular.sqlite3";
pub(super) const PRE_UPGRADE: &str = "soular.pre-upgrade.sqlite3";

pub(crate) struct Database {
    pub(crate) connection: SqliteConnection,
    pub(crate) player_directory: super::history::DirectoryCache,
    _lock: File,
}

impl Database {
    pub(crate) fn open(root: &Path) -> Result<Self> {
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            directory.mode(0o700);
        }
        directory
            .recursive(true)
            .create(root)
            .map_err(|_| DatabaseError::Directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("soular.lock"))
            .map_err(|_| DatabaseError::Directory)?;
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => DatabaseError::InUse,
            fs::TryLockError::Error(_) => DatabaseError::Directory,
        })?;
        let path = root.join(FILE_NAME);
        if path.try_exists().map_err(|_| DatabaseError::Directory)? {
            check_header(&path)?;
        } else {
            create(root, &path)?;
        }
        let mut connection = connect(&path)?;
        if migrations::needs_upgrade(&mut connection)? {
            let backup = snapshot(&mut connection, root)?;
            backup
                .persist(root.join(PRE_UPGRADE))
                .map_err(|_| DatabaseError::Backup)?;
            migrations::apply(&mut connection)?;
            connection = connect(&path)?;
            migrations::verify(&mut connection)?;
        }
        Ok(Self {
            connection,
            player_directory: super::history::DirectoryCache::default(),
            _lock: lock,
        })
    }

    pub(crate) fn export(&mut self, target: &Path) -> Result<()> {
        let root = target.parent().ok_or(DatabaseError::Backup)?;
        let snapshot = snapshot(&mut self.connection, root)?;
        snapshot
            .persist_noclobber(target)
            .map_err(|_| DatabaseError::Backup)?;
        Ok(())
    }
}

pub(crate) fn directory() -> Result<PathBuf> {
    ProjectDirs::from("", "", "Soular")
        .map(|dirs| dirs.data_local_dir().to_owned())
        .ok_or(DatabaseError::Directory)
}

fn check_header(path: &Path) -> Result<()> {
    const SIGNATURE: &[u8] = b"SQLite format 3\0";
    let mut header = [0; SIGNATURE.len()];
    let mut file = File::open(path).map_err(|_| DatabaseError::Directory)?;
    file.read_exact(&mut header)
        .map_err(|_| DatabaseError::Unrecognized)?;
    if header == SIGNATURE {
        Ok(())
    } else {
        Err(DatabaseError::Unrecognized)
    }
}

fn connect(path: &Path) -> Result<SqliteConnection> {
    let mut connection =
        SqliteConnection::establish(path.to_str().ok_or(DatabaseError::Directory)?)
            .map_err(|_| DatabaseError::Directory)?;
    timing::install(&mut connection);
    timing::named(&mut connection, "connection_settings").batch_execute(
        "PRAGMA busy_timeout=500;
         PRAGMA foreign_keys=ON;
         PRAGMA trusted_schema=OFF;
         PRAGMA synchronous=EXTRA;",
    )?;
    Ok(connection)
}

fn create(root: &Path, path: &Path) -> Result<()> {
    let file = NamedTempFile::new_in(root).map_err(|_| DatabaseError::Directory)?;
    let mut connection = connect(file.path())?;
    migrations::apply(&mut connection)?;
    migrations::verify(&mut connection)?;
    drop(connection);
    file.persist_noclobber(path)
        .map_err(|_| DatabaseError::Directory)?;
    Ok(())
}

fn snapshot(connection: &mut SqliteConnection, directory: &Path) -> Result<NamedTempFile> {
    let file = NamedTempFile::new_in(directory).map_err(|_| DatabaseError::Backup)?;
    let path = file.path().to_str().ok_or(DatabaseError::Backup)?;
    diesel::sql_query("VACUUM INTO ?")
        .bind::<Text, _>(path)
        .execute(timing::named(connection, "snapshot"))
        .map_err(|_| DatabaseError::Backup)?;
    let mut copy = connect(file.path()).map_err(|_| DatabaseError::Backup)?;
    migrations::verify(&mut copy).map_err(|_| DatabaseError::Backup)?;
    Ok(file)
}
