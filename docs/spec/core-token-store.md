# Tokens and token stores

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0008, ADR-0011, ADR-0015

## Scope

Covers:

- The name of one token (`TokenKey`) and the value that is stored (`StoredToken`)
- The token store trait (`TokenStore`) and its two implementations (`MemoryTokenStore`, `FileTokenStore`)

Does not cover:

- When a token is loaded, issued and refreshed. This differs by broker and is covered by each broker's authentication spec (for example [kis-auth](kis-auth.md)).

These types do not depend on a broker, so they live in `hoga-core` and the broker crates re-export them (ADR-0016). These requirements were moved here from KIS-AUTH-41~47.

## Public API

```rust
/// The name of one token. Holds no secret.
pub struct TokenKey { /* broker, environment, fingerprint of the app key */ }

impl TokenKey {
    pub fn new(broker: &str, environment: &str, app_key: &Secret) -> Result<Self>;
}

/// A token and its expiry time. The token is validated on construction.
pub struct StoredToken { /* token (secret), expiry time (jiff::Timestamp) */ }

impl StoredToken {
    pub fn new(token: impl Into<String>, expires_at: Timestamp) -> Result<Self>;
    pub fn from_secret(token: Secret, expires_at: Timestamp) -> Result<Self>;
}

pub trait TokenStore: Send + Sync + 'static {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>>;
    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>>;
    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>>;
}

impl<T: TokenStore + ?Sized> TokenStore for Arc<T> { /* delegates */ }
impl<T: TokenStore + ?Sized> TokenStore for Box<T> { /* delegates */ }

pub struct MemoryTokenStore { /* private */ }
pub struct FileTokenStore { /* private */ }

impl FileTokenStore {
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self>;
}
```

`TokenStore` is held as `dyn`, so its methods return boxed futures. The methods are called only a few times a day, so the cost of boxing does not matter.

## Requirements

### Name and value

- **CORE-TOKEN-1**: `TokenKey` consists of a broker label, an environment label and the SHA-256 fingerprint of the app key. The app key is accepted only as a `Secret`, and its original value is not kept. Code that swaps the arguments and puts the app key where a label belongs does not compile.
- **CORE-TOKEN-9**: The `Debug` output of `StoredToken` and the `Debug` and `Display` output of `TokenKey` show no part of the token or the app key (ADR-0011).
- **CORE-TOKEN-10**: `StoredToken` is not constructed, and the result is a `Decode` error, when the token is empty, is longer than 8KiB, or contains a character that is not a visible ASCII character (`!`~`~`). The token in a `StoredToken` is therefore always a valid HTTP header value. The error does not contain the token.

### Stores

- **CORE-TOKEN-2**: Only the token, the expiry time and the format version are stored. The app key and the app secret are never stored in any form.
- **CORE-TOKEN-3**: `FileTokenStore` uses one file per `TokenKey`. The file name is built from the broker, the environment and the first 16 characters of the fingerprint. The broker and environment labels accept only lowercase ASCII letters and digits; any other character is a `Configuration` error when the `TokenKey` is created. This keeps the file name from escaping the directory.
- **CORE-TOKEN-4**: On Unix-like systems the token file is created with permissions `0600`. If an existing file can be read or written by anyone other than its owner, it is not read and a `Configuration` error is returned. Permissions are checked on the opened file.
- **CORE-TOKEN-5**: If the directory does not exist, it is created with permissions `0700`. If an existing directory can be written by anyone other than its owner, `FileTokenStore::new` returns a `Configuration` error.
- **CORE-TOKEN-6**: Saving writes to a new temporary file in the same directory, syncs it, and then renames it. The existing file stays intact even if the process is interrupted while writing. The temporary file's name is built from the process ID, the time and a sequence number; an existing file is left untouched and another name is chosen. After the rename the directory is synced too (Unix-like systems; a failure is ignored).
- **CORE-TOKEN-7**: The token is treated as absent when the file's contents cannot be parsed, the format version is unknown, the token fails CORE-TOKEN-10, the file is not a regular file, or the file is larger than 64KiB. The next save overwrites it.
- **CORE-TOKEN-12**: A path that exists but is not a regular file (a directory or a FIFO, for example) is not opened, and the token is treated as absent. Opening a FIFO would wait for a writer without end.
- **CORE-TOKEN-13**: After a successful save, temporary files of the same `TokenKey` that were last modified an hour or more ago are removed. They are what a process interrupted between writing and renaming leaves behind, and they hold a token. Newer temporary files, which another process may be writing, and files of other keys are left alone. A failure to remove one is ignored.
- **CORE-TOKEN-8**: `MemoryTokenStore` writes nothing to disk.
- **CORE-TOKEN-11**: `Arc<T>` and `Box<T>` are `TokenStore` when `T` is `TokenStore`. A store can be shared with other parts of the program.

## Errors

| Kind | Case |
|---|---|
| `Configuration` | A `TokenKey` with an invalid label; a file or directory whose permissions are too broad; a path that is not a directory |
| `Storage` | The file could not be read or written |
| `Decode` | A token that cannot be used in a `StoredToken` (CORE-TOKEN-10) |

## Edge cases

- **Operating systems with a different permission model**: The permission checks and settings of CORE-TOKEN-4 and CORE-TOKEN-5 are not performed.
- **File owner**: The store checks whether anyone other than the owner can access the file, but not whether the owner is the current user. The standard library alone cannot obtain the current user's ID without `unsafe`. When the directory is writable only by its owner (CORE-TOKEN-5), another user cannot replace the file.
- **Concurrent saves**: When two processes save the same file at the same time, the one that renames last wins. Either way the file is intact.
- **Leftover temporary files**: Temporary files left by an interrupted save are not deleted, because another process may be writing them.

## Open questions

None.
