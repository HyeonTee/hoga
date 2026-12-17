//! 메모리 저장소 (KIS-AUTH-47).

use std::collections::HashMap;
use std::future::ready;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::{BoxFuture, StoredToken, TokenKey, TokenStore};
use crate::error::Result;

/// 토큰을 메모리에만 두는 저장소. 디스크에 아무것도 쓰지 않는다.
///
/// 저장소를 지정하지 않은 클라이언트가 쓰는 기본값이다. 프로세스가 끝나면 토큰이
/// 사라지므로, 프로그램을 자주 다시 실행한다면 [`FileTokenStore`](super::FileTokenStore)를
/// 쓴다.
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    tokens: Mutex<HashMap<TokenKey, StoredToken>>,
}

impl MemoryTokenStore {
    /// 빈 저장소를 만든다.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn tokens(&self) -> MutexGuard<'_, HashMap<TokenKey, StoredToken>> {
        // 잠금을 쥔 채 패닉할 수 있는 코드가 없고, 표의 내용은 항목 단위로만 바뀌므로
        // 오염된 잠금도 그대로 쓴다.
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TokenStore for MemoryTokenStore {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>> {
        Box::pin(ready(Ok(self.tokens().get(key).cloned())))
    }

    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>> {
        self.tokens().insert(key.clone(), token.clone());
        Box::pin(ready(Ok(())))
    }

    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>> {
        self.tokens().remove(key);
        Box::pin(ready(Ok(())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::Environment;
    use crate::token::test_support::*;

    #[tokio::test]
    async fn kis_auth_47_round_trips_a_token_in_memory() {
        let store = MemoryTokenStore::new();
        let key = key(Environment::Paper);

        assert!(store.load(&key).await.unwrap().is_none());

        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();
        let loaded = store.load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
        assert_eq!(loaded.expires_at(), at(100));
    }

    #[tokio::test]
    async fn save_replaces_the_previous_token() {
        let store = MemoryTokenStore::new();
        let key = key(Environment::Paper);

        store
            .save(&key, &StoredToken::new("old", at(100)))
            .await
            .unwrap();
        store
            .save(&key, &StoredToken::new("new", at(200)))
            .await
            .unwrap();

        let loaded = store.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "new");
        assert_eq!(loaded.expires_at(), at(200));
    }

    #[tokio::test]
    async fn kis_auth_40_paper_and_live_tokens_do_not_mix() {
        let store = MemoryTokenStore::new();

        store
            .save(
                &key(Environment::Paper),
                &StoredToken::new("paper", at(100)),
            )
            .await
            .unwrap();

        assert!(store.load(&key(Environment::Live)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn remove_deletes_the_token_and_tolerates_a_missing_one() {
        let store = MemoryTokenStore::new();
        let key = key(Environment::Paper);
        store
            .save(&key, &StoredToken::new(TOKEN, at(100)))
            .await
            .unwrap();

        store.remove(&key).await.unwrap();
        store.remove(&key).await.unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }
}
