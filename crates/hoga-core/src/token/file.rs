//! 파일 저장소 (CORE-TOKEN-2 ~ CORE-TOKEN-7).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{BoxFuture, StoredToken, TokenKey, TokenStore};
use crate::error::{Error, ErrorKind, Result};
use crate::secret::Secret;

/// 파일 형식의 버전. 형식을 바꾸면 올린다. 모르는 버전의 파일은 없는 것으로 본다.
const FORMAT_VERSION: u32 = 1;

/// 임시 파일 이름이 한 프로세스 안에서 겹치지 않게 하는 번호.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 읽는 토큰 파일의 최대 크기. 정상 파일은 500바이트 안팎이다.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// 임시 파일 이름이 겹칠 때 다른 이름으로 다시 시도하는 횟수.
const TEMP_ATTEMPTS: u32 = 16;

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
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error("토큰 파일을 열 수 없습니다", path, error)),
    };
    // 경로가 아니라 연 파일의 권한을 본다. 검사와 읽기 사이에 파일이 바뀌어도 읽는 것은
    // 검사한 그 파일이다.
    let metadata = file
        .metadata()
        .map_err(|error| storage_error("토큰 파일을 확인할 수 없습니다", path, error))?;
    check_file_permissions(&metadata, path)?;
    // 일반 파일이 아니거나(FIFO 등) 지나치게 큰 파일은 읽지 않는다 (CORE-TOKEN-7).
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Ok(None);
    }

    let mut contents = Zeroizing::new(Vec::new());
    file.take(MAX_FILE_BYTES)
        .read_to_end(&mut contents)
        .map_err(|error| storage_error("토큰 파일을 읽을 수 없습니다", path, error))?;

    // 해석할 수 없는 파일은 없는 것으로 본다 (CORE-TOKEN-7).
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
    // 헤더에 쓸 수 없는 토큰이 든 파일도 없는 것으로 본다. 새로 받은 토큰이 덮어쓴다.
    Ok(StoredToken::from_secret(token, expires_at).ok())
}

fn save(path: &Path, token: &StoredToken) -> Result<()> {
    let expires_at = u64::try_from(token.expires_at().as_second()).map_err(|_| {
        Error::new(
            ErrorKind::Storage,
            "만료 시각이 1970년보다 이른 토큰은 저장할 수 없습니다",
        )
    })?;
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
    // 온전하다 (CORE-TOKEN-6).
    let temp = write_temp_file(path, &contents)
        .map_err(|error| storage_error("토큰 파일을 쓸 수 없습니다", path, error))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(storage_error("토큰 파일을 쓸 수 없습니다", path, error));
    }
    sync_parent(path);
    Ok(())
}

/// 이름 바꾸기를 디스크에 남긴다. 실패해도 파일 내용은 이미 온전하므로 무시한다.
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
        Err(error) => Err(storage_error("토큰 파일을 지울 수 없습니다", path, error)),
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    // 컨테이너마다 프로세스 번호가 같을 수 있으므로 시각도 섞는다.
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

/// 새 임시 파일에 쓰고 그 경로를 돌려준다. 다른 프로세스의 임시 파일은 건드리지 않는다.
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
fn check_file_permissions(metadata: &fs::Metadata, path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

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
        // 다른 프로세스가 쓰는 중인 임시 파일이라고 본다.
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
        // 토큰 파일이 있어야 할 자리에 디렉터리가 있으면 쓸 수 없다.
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
