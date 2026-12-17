//! 파일 저장소 (KIS-AUTH-41 ~ KIS-AUTH-46).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{BoxFuture, StoredToken, TokenKey, TokenStore};
use crate::error::{Error, ErrorKind, Result};
use crate::secret::Secret;

/// 파일 형식의 버전. 형식을 바꾸면 올린다. 모르는 버전의 파일은 없는 것으로 본다.
const FORMAT_VERSION: u32 = 1;

/// 임시 파일 이름이 한 프로세스 안에서 겹치지 않게 하는 번호.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 토큰을 파일에 두는 저장소.
///
/// 프로그램을 다시 실행해도 토큰을 다시 발급받지 않게 해 준다. 같은 디렉터리를 쓰는
/// 여러 프로세스는 토큰을 함께 쓴다.
///
/// 디렉터리 하나를 받아, 토큰 이름마다 파일 하나를 둔다. 파일에는 토큰, 만료 시각,
/// 형식 버전만 들어가며 앱 키와 시크릿은 들어가지 않는다.
///
/// # 권한
///
/// 유닉스 계열에서는 파일을 소유자만 읽고 쓸 수 있게(`0600`) 만든다. 이미 있는 파일이나
/// 디렉터리의 권한이 그보다 넓으면 쓰지 않고 오류를 낸다. 권한 모델이 다른
/// 운영체제에서는 이 검사와 설정을 하지 않으므로, 디렉터리의 접근 권한을 직접 관리해야
/// 한다.
///
/// ```no_run
/// use hoga_kis::FileTokenStore;
///
/// let store = FileTokenStore::new("/home/me/.local/state/my-bot/tokens")?;
/// # Ok::<(), hoga_kis::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    dir: PathBuf,
}

impl FileTokenStore {
    /// 토큰 파일을 둘 디렉터리로 저장소를 만든다.
    ///
    /// 디렉터리가 없으면 소유자만 접근할 수 있게(`0700`) 만든다.
    ///
    /// # Errors
    ///
    /// - 경로가 디렉터리가 아니거나, 소유자 외의 사용자가 쓸 수 있는 디렉터리면
    ///   [`ErrorKind::Configuration`]
    /// - 디렉터리를 확인하거나 만들지 못하면 [`ErrorKind::Storage`]
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        match fs::metadata(&dir) {
            Ok(metadata) if metadata.is_dir() => check_dir_permissions(&metadata, &dir)?,
            Ok(_) => {
                return Err(Error::new(
                    ErrorKind::Configuration,
                    format!("토큰 저장 경로가 디렉터리가 아닙니다: {}", dir.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => create_private_dir(&dir)?,
            Err(error) => return Err(storage_error("디렉터리를 확인할 수 없습니다", &dir, error)),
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

/// 파일에 쓰는 모양. 토큰을 복사하지 않도록 빌려서 쓴다.
#[derive(Serialize)]
struct RecordRef<'a> {
    version: u32,
    access_token: &'a str,
    expires_at: u64,
}

/// 파일에서 읽는 모양. 만료 시각은 유닉스 시각(초)이다.
#[derive(Deserialize)]
struct Record {
    version: u32,
    access_token: String,
    expires_at: u64,
}

/// 파일 입출력을 비동기 실행기의 작업 스레드 밖에서 돌린다.
async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => Err(
            Error::new(ErrorKind::Storage, "토큰 저장소 작업이 끝나지 못했습니다")
                .with_source(error),
        ),
    }
}

fn load(path: &Path) -> Result<Option<StoredToken>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error("토큰 파일을 열 수 없습니다", path, error)),
    };
    // 경로가 아니라 연 파일의 권한을 본다. 검사와 읽기 사이에 파일이 바뀌어도 읽는 것은
    // 검사한 그 파일이다.
    check_file_permissions(&file, path)?;

    let mut contents = Zeroizing::new(Vec::new());
    file.read_to_end(&mut contents)
        .map_err(|error| storage_error("토큰 파일을 읽을 수 없습니다", path, error))?;

    // 해석할 수 없는 파일은 없는 것으로 본다 (KIS-AUTH-46).
    let Ok(record) = serde_json::from_slice::<Record>(&contents) else {
        return Ok(None);
    };
    let token = Secret::new(record.access_token);
    if record.version != FORMAT_VERSION {
        return Ok(None);
    }
    let Some(expires_at) = UNIX_EPOCH.checked_add(Duration::from_secs(record.expires_at)) else {
        return Ok(None);
    };
    Ok(Some(StoredToken::from_secret(token, expires_at)))
}

fn save(path: &Path, token: &StoredToken) -> Result<()> {
    let expires_at = token
        .expires_at()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| {
            Error::new(
                ErrorKind::Storage,
                "만료 시각이 1970년보다 이른 토큰은 저장할 수 없습니다",
            )
        })?
        .as_secs();
    let record = RecordRef {
        version: FORMAT_VERSION,
        access_token: token.expose_token(),
        expires_at,
    };
    let contents =
        Zeroizing::new(serde_json::to_vec(&record).map_err(|_| {
            Error::new(ErrorKind::Storage, "토큰을 파일 형식으로 바꿀 수 없습니다")
        })?);

    // 같은 디렉터리의 임시 파일에 다 쓴 뒤 이름을 바꾼다. 도중에 중단되어도 기존 파일은
    // 온전하다 (KIS-AUTH-45).
    let temp = temp_path(path);
    let written = write_private_file(&temp, &contents).and_then(|()| fs::rename(&temp, path));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(storage_error("토큰 파일을 쓸 수 없습니다", path, error));
    }
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(storage_error("토큰 파일을 지울 수 없습니다", path, error)),
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut name = std::ffi::OsString::from(".");
    if let Some(file_name) = path.file_name() {
        name.push(file_name);
    }
    name.push(format!(".{}.{sequence}.tmp", std::process::id()));
    path.with_file_name(name)
}

fn write_private_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    // 같은 프로세스 번호를 썼던 이전 실행이 남긴 파일이 있을 수 있다.
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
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
        .map_err(|error| storage_error("디렉터리를 만들 수 없습니다", dir, error))
}

#[cfg(unix)]
fn check_dir_permissions(metadata: &fs::Metadata, dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if metadata.permissions().mode() & 0o022 != 0 {
        return Err(Error::new(
            ErrorKind::Configuration,
            format!(
                "토큰 디렉터리를 소유자 외의 사용자가 쓸 수 있습니다: {}",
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
fn check_file_permissions(file: &File, path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let metadata = file
        .metadata()
        .map_err(|error| storage_error("토큰 파일의 권한을 확인할 수 없습니다", path, error))?;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(Error::new(
            ErrorKind::Configuration,
            format!(
                "토큰 파일을 소유자 외의 사용자가 읽거나 쓸 수 있습니다: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_file_permissions(_file: &File, _path: &Path) -> Result<()> {
    Ok(())
}

fn storage_error(what: &str, path: &Path, source: io::Error) -> Error {
    Error::new(ErrorKind::Storage, format!("{what}: {}", path.display())).with_source(source)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::environment::Environment;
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
        let key = key(Environment::Paper);

        assert!(store.load(&key).await.unwrap().is_none());

        store
            .save(&key, &StoredToken::new(TOKEN, at(1_797_572_111)))
            .await
            .unwrap();
        let loaded = store.load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
        assert_eq!(loaded.expires_at(), at(1_797_572_111));
    }

    #[tokio::test]
    async fn a_second_store_on_the_same_directory_sees_the_token() {
        let dir = TempDir::new().unwrap();
        let key = key(Environment::Paper);
        store_in(&dir)
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();

        let loaded = store_in(&dir).load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
    }

    #[tokio::test]
    async fn kis_auth_41_file_holds_only_token_expiry_and_version() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        store
            .save(&key, &StoredToken::new(TOKEN, at(1_797_572_111)))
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
        assert!(!text.contains(APP_SECRET));
    }

    #[tokio::test]
    async fn kis_auth_42_each_key_gets_its_own_file_named_after_it() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let paper = key(Environment::Paper);
        let live = key(Environment::Live);

        store
            .save(&paper, &StoredToken::new("paper", at(100)))
            .await
            .unwrap();
        store
            .save(&live, &StoredToken::new("live", at(200)))
            .await
            .unwrap();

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
    async fn kis_auth_43_token_file_is_created_owner_only() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);

        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();

        assert_eq!(mode_of(&store.path_for(&key)), 0o600);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kis_auth_43_refuses_to_read_a_file_others_can_access() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();

        for mode in [0o640, 0o604, 0o620, 0o602, 0o644, 0o666] {
            set_mode(&store.path_for(&key), mode);

            let error = store.load(&key).await.unwrap_err();

            assert_eq!(error.kind(), ErrorKind::Configuration, "{mode:o}");
            assert!(!format!("{error} {error:?}").contains(TOKEN));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kis_auth_43_saving_over_a_wide_open_file_leaves_it_owner_only() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        store
            .save(&key, &StoredToken::new("old", at(100)))
            .await
            .unwrap();
        set_mode(&store.path_for(&key), 0o644);

        store
            .save(&key, &StoredToken::new("new", at(200)))
            .await
            .unwrap();

        assert_eq!(mode_of(&store.path_for(&key)), 0o600);
        let loaded = store.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn kis_auth_44_missing_directory_is_created_owner_only() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("a").join("b");

        FileTokenStore::new(&target).unwrap();

        assert_eq!(mode_of(&target), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn kis_auth_44_refuses_a_directory_others_can_write() {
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
    fn kis_auth_44_accepts_a_directory_others_can_only_read() {
        let dir = TempDir::new().unwrap();
        set_mode(dir.path(), 0o755);

        FileTokenStore::new(dir.path()).unwrap();
    }

    #[test]
    fn kis_auth_44_refuses_a_path_that_is_not_a_directory() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("not-a-directory");
        fs::write(&file, b"x").unwrap();

        let error = FileTokenStore::new(&file).unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Configuration);
    }

    #[tokio::test]
    async fn kis_auth_45_save_leaves_no_temporary_files_behind() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);

        for round in 0..3 {
            store
                .save(&key, &StoredToken::new(TOKEN, at(100 + round)))
                .await
                .unwrap();
        }

        assert_eq!(
            file_names(&dir.path().join("tokens")),
            [format!("{key}.json")]
        );
    }

    #[tokio::test]
    async fn kis_auth_45_an_interrupted_write_does_not_damage_the_existing_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();
        // 쓰다가 중단된 프로세스가 남긴 임시 파일.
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
    async fn kis_auth_45_concurrent_saves_leave_one_intact_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);

        let mut tasks = Vec::new();
        for n in 0..16_u64 {
            let store = store.clone();
            let key = key.clone();
            tasks.push(tokio::spawn(async move {
                store
                    .save(&key, &StoredToken::new(format!("token-{n}"), at(n)))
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
    async fn kis_auth_46_unreadable_contents_count_as_no_token() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        let path = store.path_for(&key);

        for contents in [
            "",
            "not json",
            "{}",
            r#"{"version":1,"access_token":"t"}"#,
            r#"{"version":1,"access_token":7,"expires_at":100}"#,
            r#"{"version":1,"access_token":"t","expires_at":"soon"}"#,
            r#"{"version":1,"access_token":"t","expires_at":-1}"#,
        ] {
            write_private_file(&path, contents.as_bytes()).unwrap();

            assert!(store.load(&key).await.unwrap().is_none(), "{contents}");
        }
    }

    #[tokio::test]
    async fn kis_auth_46_unknown_format_version_counts_as_no_token() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        write_private_file(
            &store.path_for(&key),
            br#"{"version":2,"access_token":"from-the-future","expires_at":100}"#,
        )
        .unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn kis_auth_46_next_save_overwrites_an_unreadable_file() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        write_private_file(&store.path_for(&key), b"garbage").unwrap();

        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();

        let loaded = store.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), TOKEN);
    }

    #[tokio::test]
    async fn remove_deletes_the_file_and_tolerates_a_missing_one() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();

        store.remove(&key).await.unwrap();
        store.remove(&key).await.unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
        assert!(file_names(&dir.path().join("tokens")).is_empty());
    }

    #[tokio::test]
    async fn storage_failure_is_reported_as_a_storage_error() {
        let dir = TempDir::new().unwrap();
        let store = store_in(&dir);
        let key = key(Environment::Paper);
        // 토큰 파일이 있어야 할 자리에 디렉터리가 있으면 쓸 수 없다.
        fs::create_dir(store.path_for(&key)).unwrap();

        let error = store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Storage);
        assert!(!format!("{error} {error:?}").contains(TOKEN));
        assert_eq!(
            file_names(&dir.path().join("tokens")),
            [format!("{key}.json")]
        );
    }
}
