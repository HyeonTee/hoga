//! The in-memory token store (CORE-TOKEN-8).

use std::collections::HashMap;
use std::future::ready;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::{BoxFuture, StoredToken, TokenKey, TokenStore};
use crate::error::Result;

/// A token store that keeps tokens in memory only. Nothing is written to disk.
///
/// The tokens are gone when the process exits. Brokers limit how often a token can be issued
/// (for example, once a minute), so issuance may be rejected if the program is restarted at
/// short intervals. In that case use [`FileTokenStore`](super::FileTokenStore).
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    tokens: Mutex<HashMap<TokenKey, StoredToken>>,
}

impl MemoryTokenStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn tokens(&self) -> MutexGuard<'_, HashMap<TokenKey, StoredToken>> {
        // No code can panic while holding the lock, and the map only ever changes one entry
        // at a time, so a poisoned lock is used as is.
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
    use crate::token::test_support::*;

    #[tokio::test]
    async fn core_token_8_round_trips_a_token_in_memory() {
        let store = MemoryTokenStore::new();
        let key = key("paper");

        assert!(store.load(&key).await.unwrap().is_none());

        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();
        let loaded = store.load(&key).await.unwrap().unwrap();

        assert_eq!(loaded.expose_token(), TOKEN);
        assert_eq!(loaded.expires_at(), at(100));
    }

    #[tokio::test]
    async fn save_replaces_the_previous_token() {
        let store = MemoryTokenStore::new();
        let key = key("paper");

        store.save(&key, &stored("old", at(100))).await.unwrap();
        store.save(&key, &stored("new", at(200))).await.unwrap();

        let loaded = store.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "new");
        assert_eq!(loaded.expires_at(), at(200));
    }

    #[tokio::test]
    async fn core_token_1_paper_and_live_tokens_do_not_mix() {
        let store = MemoryTokenStore::new();

        store
            .save(&key("paper"), &stored("paper", at(100)))
            .await
            .unwrap();

        assert!(store.load(&key("live")).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn remove_deletes_the_token_and_tolerates_a_missing_one() {
        let store = MemoryTokenStore::new();
        let key = key("paper");
        store.save(&key, &stored(TOKEN, at(100))).await.unwrap();

        store.remove(&key).await.unwrap();
        store.remove(&key).await.unwrap();

        assert!(store.load(&key).await.unwrap().is_none());
    }
}
