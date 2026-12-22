//! The file token store (CORE-TOKEN-2 to CORE-TOKEN-7).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{BoxFuture, StoredToken, TokenKey, TokenStore};
use crate::error::{Error, ErrorKind, Result};
use crate::secret::Secret;

/// The version of the file format. Bump it when the format changes. A file with an unknown
/// version is treated as absent.
const FORMAT_VERSION: u32 = 1;

/// A counter that keeps temporary file names from colliding within one process.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The largest token file that is read. A normal file is around 500 bytes.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// How many times to try again with a different name when a temporary file name collides.
const TEMP_ATTEMPTS: u32 = 16;

/// How old a temporary file must be before a save removes it (CORE-TOKEN-13). A save takes
/// far less, so a file this old belongs to a process that was interrupted.
const STALE_TEMP_AGE: Duration = Duration::from_secs(60 * 60);

/// A token store that keeps tokens in files.
///
/// It saves the program from issuing a new token every time it restarts. Processes that use
/// the same directory share the tokens.
///
/// The store takes one directory and keeps one file per token key. A file contains only the
/// token, the expiry time and the format version. It never contains the app key or the app
/// secret.
///
/// # Permissions
///
/// On Unix-like systems, files are created readable and writable by the owner only (`0600`).
/// If an existing file or directory has broader permissions, the store does not use it and
/// returns an error. On operating systems with a different permission model these checks and
/// settings are skipped, so you must manage access to the directory yourself.
///
/// ```no_run
/// use hoga_core::FileTokenStore;
///
/// let store = FileTokenStore::new("/home/me/.local/state/my-bot/tokens")?;
/// # Ok::<(), hoga_core::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    dir: PathBuf,
}

impl FileTokenStore {
    /// Creates a store that keeps token files in `dir`.
    ///
    /// If the directory does not exist, it is created accessible by the owner only (`0700`).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Configuration`] if the path is not a directory, or is a directory that
    ///   users other than the owner can write to
    /// - [`ErrorKind::Storage`] if the directory cannot be checked or created
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        match fs::metadata(&dir) {
            Ok(metadata) if metadata.is_dir() => check_dir_permissions(&metadata, &dir)?,
            Ok(_) => {
                return Err(Error::new(
                    ErrorKind::Configuration,
                    format!("token store path is not a directory: {}", dir.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => create_private_dir(&dir)?,
            Err(error) => return Err(storage_error("cannot check the directory", &dir, error)),
        }
        Ok(Self { dir })
    }

    fn path_for(&self, key: &TokenKey) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }
}

impl TokenStore for FileTokenStore {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>> {
        let path = self.path_for(key);
        Box::pin(run_blocking(move || load(&path)))
    }

    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>> {
        let path = self.path_for(key);
        let token = token.clone();
        Box::pin(run_blocking(move || save(&path, &token)))
    }

    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>> {
        let path = self.path_for(key);
        Box::pin(run_blocking(move || remove(&path)))
    }
}

/// The shape written to a file. It borrows the token so that the token is not copied.
#[derive(Serialize)]
struct RecordRef<'a> {
    version: u32,
    access_token: &'a str,
    expires_at: u64,
}

/// The shape read from a file. The expiry time is a Unix time in seconds.
#[derive(Deserialize)]
struct Record {
    version: u32,
    access_token: String,
    expires_at: u64,
}

/// Runs file I/O off the worker threads of the async executor.
async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => Err(Error::new(
            ErrorKind::Storage,
            "token store task did not run to completion",
        )
        .with_source(error)),
    }
}

fn load(path: &Path) -> Result<Option<StoredToken>> {
    // Something that is not a regular file is not opened at all: opening a FIFO would wait
    // for a writer forever (CORE-TOKEN-12). The open file is checked again below.
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error("cannot inspect the token file", path, error)),
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error("cannot open the token file", path, error)),
    };
    // Check the permissions of the open file, not of the path. Even if the file is replaced
    // between the check and the read, what is read is the file that was checked.
    let metadata = file
        .metadata()
        .map_err(|error| storage_error("cannot inspect the token file", path, error))?;
    check_file_permissions(&metadata, path)?;
    // A file that is not a regular file (a FIFO, for example) or is far too large is not read
    // (CORE-TOKEN-7).
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Ok(None);
    }

    let mut contents = Zeroizing::new(Vec::new());
    file.take(MAX_FILE_BYTES)
        .read_to_end(&mut contents)
        .map_err(|error| storage_error("cannot read the token file", path, error))?;

    // A file that cannot be decoded is treated as absent (CORE-TOKEN-7).
    let Ok(record) = serde_json::from_slice::<Record>(&contents) else {
        return Ok(None);
    };
    let token = Secret::new(record.access_token);
    if record.version != FORMAT_VERSION {
        return Ok(None);
    }
    let expires_at = i64::try_from(record.expires_at)
        .ok()
        .and_then(|seconds| Timestamp::from_second(seconds).ok());
    let Some(expires_at) = expires_at else {
        return Ok(None);
    };
    // A file whose token cannot be used as a header value is treated as absent too. A newly
    // issued token will overwrite it.
    Ok(StoredToken::from_secret(token, expires_at).ok())
}

fn save(path: &Path, token: &StoredToken) -> Result<()> {
    let expires_at = u64::try_from(token.expires_at().as_second()).map_err(|_| {
        Error::new(
            ErrorKind::Storage,
            "cannot store a token that expires before 1970",
        )
    })?;
    let record = RecordRef {
        version: FORMAT_VERSION,
        access_token: token.expose_token(),
        expires_at,
    };
    let contents = Zeroizing::new(serde_json::to_vec(&record).map_err(|_| {
        Error::new(
            ErrorKind::Storage,
            "cannot serialize the token to the file format",
        )
    })?);

    // Write everything to a temporary file in the same directory, then rename it. If the
    // write is interrupted, the existing file stays intact (CORE-TOKEN-6).
    let temp = write_temp_file(path, &contents)
        .map_err(|error| storage_error("cannot write the token file", path, error))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(storage_error("cannot write the token file", path, error));
    }
    sync_parent(path);
    remove_stale_temp_files(path);
    Ok(())
}

/// Removes temporary files of this token file that an interrupted process left behind
/// (CORE-TOKEN-13). A failure is ignored: the save itself has succeeded.
fn remove_stale_temp_files(path: &Path) {
    let (Some(dir), Some(file_name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let mut prefix = std::ffi::OsString::from(".");
    prefix.push(file_name);
    prefix.push(".");
    let Some(prefix) = prefix.to_str() else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let ours = name
            .to_str()
            .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".tmp"));
        let stale = ours
            && entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= STALE_TEMP_AGE);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Persists the rename to disk. A failure is ignored because the file contents are already
/// intact.
fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Ok(dir) = File::open(dir)
    {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(storage_error("cannot remove the token file", path, error)),
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    // Process ids can be the same across containers, so the time is mixed in as well.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    let mut name = std::ffi::OsString::from(".");
    if let Some(file_name) = path.file_name() {
        name.push(file_name);
    }
    name.push(format!(".{}.{nanos}.{sequence}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// Writes to a new temporary file and returns its path. Temporary files of other processes
/// are left untouched.
fn write_temp_file(path: &Path, contents: &[u8]) -> io::Result<PathBuf> {
    let mut attempts = 0;
    loop {
        let temp = temp_path(path);
        match write_private_file(&temp, contents) {
            Ok(()) => return Ok(temp),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                attempts += 1;
                if attempts >= TEMP_ATTEMPTS {
                    return Err(error);
                }
            }
            Err(error) => {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
        }
    }
}

fn write_private_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

fn create_private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|error| storage_error("cannot create the directory", dir, error))
}

#[cfg(unix)]
fn check_dir_permissions(metadata: &fs::Metadata, dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if metadata.permissions().mode() & 0o022 != 0 {
        return Err(Error::new(
            ErrorKind::Configuration,
            format!(
                "token directory is writable by users other than the owner: {}",
                dir.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_dir_permissions(_metadata: &fs::Metadata, _dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn check_file_permissions(metadata: &fs::Metadata, path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(Error::new(
            ErrorKind::Configuration,
            format!(
                "token file is readable or writable by users other than the owner: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_file_permissions(_metadata: &fs::Metadata, _path: &Path) -> Result<()> {
    Ok(())
}

fn storage_error(what: &str, path: &Path, source: io::Error) -> Error {
    Error::new(ErrorKind::Storage, format!("{what}: {}", path.display())).with_source(source)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::token::test_support::*;

    fn store_in(dir: &TempDir) -> FileTokenStore {
        FileTokenStore::new(dir.path().join("tokens")).unwrap()
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[tokio::test]
    async fn round_trips_a_token_through_a_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");

        assert!(store.load(&key).await.unwrap().is_none());

        store
            .save(&key, &stored(TOKEN, at(1_797_572_111)))
            .await
            .unwrap();
        let loaded = store.load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
        assert_eq!(loaded.expires_at(), at(1_797_572_111));
    }

    #[tokio::test]
    async fn a_second_store_on_the_same_directory_sees_the_token() {
        let dir = TempDir::new().unwrap();
        let key = key("paper");
        store_in(&dir)
            .save(&key, &stored(TOKEN, at(100)))
            .await
            .unwrap();

        let loaded = store_in(&dir).load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
    }

    #[tokio::test]
    async fn core_token_2_file_holds_only_token_expiry_and_version() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        store
            .save(&key, &stored(TOKEN, at(1_797_572_111)))
            .await
            .unwrap();

        let text = fs::read_to_string(store.path_for(&key)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut fields: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();

        assert_eq!(fields, ["access_token", "expires_at", "version"]);
        assert_eq!(json["version"], 1);
        assert_eq!(json["expires_at"], 1_797_572_111_u64);
        assert!(!text.contains(APP_KEY));
    }

    #[tokio::test]
    async fn core_token_3_each_key_gets_its_own_file_named_after_it() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let paper = key("paper");
        let live = key("live");

        store.save(&paper, &stored("paper", at(100))).await.unwrap();
        store.save(&live, &stored("live", at(200))).await.unwrap();

        assert_eq!(
            file_names(&dir.path().join("tokens")),
            [format!("{live}.json"), format!("{paper}.json")]
        );
        let loaded = store.load(&paper).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "paper");
        let loaded = store.load(&live).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "live");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn core_token_4_token_file_is_created_owner_only() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");

        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        assert_eq!(mode_of(&store.path_for(&key)), 0o600);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn core_token_4_refuses_to_read_a_file_others_can_access() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        for mode in [0o640, 0o604, 0o620, 0o602, 0o644, 0o666] {
            set_mode(&store.path_for(&key), mode);

            let error = store.load(&key).await.unwrap_err();

            assert_eq!(error.kind(), ErrorKind::Configuration, "{mode:o}");
            assert!(!format!("{error} {error:?}").contains(TOKEN));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn core_token_4_saving_over_a_wide_open_file_leaves_it_owner_only() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        store.save(&key, &stored("old", at(100))).await.unwrap();
        set_mode(&store.path_for(&key), 0o644);

        store.save(&key, &stored("new", at(200))).await.unwrap();

        assert_eq!(mode_of(&store.path_for(&key)), 0o600);
        let loaded = store.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn core_token_5_missing_directory_is_created_owner_only() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("a").join("b");

        FileTokenStore::new(&target).unwrap();

        assert_eq!(mode_of(&target), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn core_token_5_refuses_a_directory_others_can_write() {
        let dir = TempDir::new().unwrap();

        for mode in [0o720, 0o702, 0o770, 0o777] {
            set_mode(dir.path(), mode);

            let error = FileTokenStore::new(dir.path()).unwrap_err();

            assert_eq!(error.kind(), ErrorKind::Configuration, "{mode:o}");
        }
        set_mode(dir.path(), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn core_token_5_accepts_a_directory_others_can_only_read() {
        let dir = TempDir::new().unwrap();
        set_mode(dir.path(), 0o755);

        FileTokenStore::new(dir.path()).unwrap();
    }

    #[test]
    fn core_token_5_refuses_a_path_that_is_not_a_directory() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("not-a-directory");
        fs::write(&file, b"x").unwrap();

        let error = FileTokenStore::new(&file).unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Configuration);
    }

    #[tokio::test]
    async fn core_token_6_save_leaves_no_temporary_files_behind() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");

        for round in 0..3 {
            store
                .save(&key, &stored(TOKEN, at(100 + round)))
                .await
                .unwrap();
        }

        assert_eq!(
            file_names(&dir.path().join("tokens")),
            [format!("{key}.json")]
        );
    }

    #[tokio::test]
    async fn core_token_6_an_interrupted_write_does_not_damage_the_existing_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();
        // A temporary file left behind by a process that was interrupted while writing.
        let leftover = dir
            .path()
            .join("tokens")
            .join(format!(".{key}.json.1.0.tmp"));
        fs::write(&leftover, b"{\"version\":1,\"access_tok").unwrap();

        let loaded = store.load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
        assert_eq!(loaded.expires_at(), at(100));
    }

    #[tokio::test]
    async fn core_token_12_a_path_that_is_not_a_regular_file_is_not_opened() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        fs::create_dir(store.path_for(&key)).unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn core_token_13_a_save_removes_old_temporary_files_of_the_same_key() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        let tokens = dir.path().join("tokens");
        let leftover = |name: String, age: Duration| {
            let path = tokens.join(name);
            fs::write(&path, b"{}").unwrap();
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
        };
        let two_hours = Duration::from_secs(2 * 60 * 60);
        leftover(format!(".{key}.json.1.0.0.tmp"), two_hours);
        // Another process may be writing this one right now.
        leftover(format!(".{key}.json.2.0.0.tmp"), Duration::ZERO);
        // Not a temporary file of this key.
        leftover(".other.json.1.0.0.tmp".to_owned(), two_hours);
        leftover("notes.txt".to_owned(), two_hours);

        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        assert_eq!(
            file_names(&tokens),
            [
                format!(".{key}.json.2.0.0.tmp"),
                ".other.json.1.0.0.tmp".to_owned(),
                format!("{key}.json"),
                "notes.txt".to_owned(),
            ]
        );
    }

    #[tokio::test]
    async fn core_token_6_concurrent_saves_leave_one_intact_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");

        let mut tasks = Vec::new();
        for n in 0..16_i64 {
            let store = store.clone();
            let key = key.clone();
            tasks.push(tokio::spawn(async move {
                store
                    .save(&key, &stored(&format!("token-{n}"), at(n)))
                    .await
            }));
        }
        for task in tasks {
            task.await.unwrap().unwrap();
        }

        let loaded = store.load(&key).await.unwrap().unwrap();
        assert!(loaded.expose_token().starts_with("token-"));
        assert_eq!(
            file_names(&dir.path().join("tokens")),
            [format!("{key}.json")]
        );
    }

    #[tokio::test]
    async fn core_token_7_unreadable_contents_count_as_no_token() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        let path = store.path_for(&key);

        for contents in [
            "",
            "not json",
            "{}",
            r#"{"version":1,"access_token":"t"}"#,
            r#"{"version":1,"access_token":7,"expires_at":100}"#,
            r#"{"version":1,"access_token":"t","expires_at":"soon"}"#,
            r#"{"version":1,"access_token":"t","expires_at":-1}"#,
            r#"{"version":1,"access_token":"","expires_at":100}"#,
            r#"{"version":1,"access_token":"bad token","expires_at":100}"#,
            r#"{"version":1,"access_token":"bad\ntoken","expires_at":100}"#,
        ] {
            let _ = fs::remove_file(&path);
            write_private_file(&path, contents.as_bytes()).unwrap();

            assert!(store.load(&key).await.unwrap().is_none(), "{contents}");
        }
    }

    #[tokio::test]
    async fn core_token_7_an_oversized_file_counts_as_no_token() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        let padding = " ".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
        let contents = format!(r#"{{"version":1,"access_token":"t","expires_at":100}}{padding}"#);
        write_private_file(&store.path_for(&key), contents.as_bytes()).unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn core_token_7_a_path_that_is_not_a_regular_file_counts_as_no_token() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        let path = store.path_for(&key);
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn core_token_6_a_leftover_temporary_file_is_left_alone() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        // Treat this as a temporary file that another process is still writing.
        let foreign = dir
            .path()
            .join("tokens")
            .join(format!(".{key}.json.1.0.0.tmp"));
        write_private_file(&foreign, b"in progress").unwrap();

        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        assert_eq!(fs::read(&foreign).unwrap(), b"in progress");
        assert_eq!(
            store.load(&key).await.unwrap().unwrap().expose_token(),
            TOKEN
        );
    }

    #[tokio::test]
    async fn core_token_7_unknown_format_version_counts_as_no_token() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        write_private_file(
            &store.path_for(&key),
            br#"{"version":2,"access_token":"from-the-future","expires_at":100}"#,
        )
        .unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn core_token_7_next_save_overwrites_an_unreadable_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        write_private_file(&store.path_for(&key), b"garbage").unwrap();

        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        let loaded = store.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), TOKEN);
    }

    #[tokio::test]
    async fn remove_deletes_the_file_and_tolerates_a_missing_one() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        store.remove(&key).await.unwrap();
        store.remove(&key).await.unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
        assert!(file_names(&dir.path().join("tokens")).is_empty());
    }

    #[tokio::test]
    async fn storage_failure_is_reported_as_a_storage_error() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key("paper");
        // If a directory sits where the token file should be, the file cannot be written.
        fs::create_dir(store.path_for(&key)).unwrap();

        let error = store.save(&key, &stored(TOKEN, at(100))).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Storage);
        assert!(!format!("{error} {error:?}").contains(TOKEN));
        assert_eq!(
            file_names(&dir.path().join("tokens")),
            [format!("{key}.json")]
        );
    }
}
