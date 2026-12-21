//! A registry for state shared by clients that use the same key (ADR-0009).
//!
//! Rate limiters and token issuance state are shared through this registry. The registry
//! holds the state by weak reference, so once every user of a state is dropped, the state is
//! dropped too and its registry entry is removed.

use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use crate::token::TokenKey;

/// The name of one set of shared state.
///
/// It consists of the broker, the environment, the fingerprint of the app key and the
/// endpoint. If any of the four differs, the name is different. It contains no secret.
///
/// The endpoint is part of the name so that a test which points the client at a fake server
/// does not share state with the real server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SharedKey {
    token_key: TokenKey,
    base_url: String,
}

impl SharedKey {
    /// Creates a name from a token key and an endpoint.
    ///
    /// Endpoints are compared character by character, so always pass the same server in the
    /// same spelling.
    #[must_use]
    pub fn new(token_key: &TokenKey, base_url: &str) -> Self {
        Self {
            token_key: token_key.clone(),
            base_url: base_url.to_owned(),
        }
    }

    /// Returns the token key.
    #[must_use]
    pub fn token_key(&self) -> &TokenKey {
        &self.token_key
    }
}

/// A registry that maps names to shared state.
///
/// A broker implementation keeps one registry per kind of state in a process-wide `static`.
/// Once every user of a returned state is dropped, the registry entry removes itself. No
/// separate cleanup is needed.
///
/// ```
/// use std::sync::LazyLock;
///
/// use hoga_core::broker::{SharedKey, SharedRegistry};
/// use hoga_core::{Secret, TokenKey};
///
/// static COUNTERS: LazyLock<SharedRegistry<u32>> = LazyLock::new(SharedRegistry::new);
///
/// let token_key = TokenKey::new("kis", "paper", &Secret::new("abc"))?;
/// let key = SharedKey::new(&token_key, "https://example.invalid");
/// let first = COUNTERS.get_or_insert_with(&key, || 7);
/// let second = COUNTERS.get_or_insert_with(&key, || 8);
/// assert_eq!((**first, **second), (7, 7));
///
/// drop((first, second));
/// assert!(!COUNTERS.contains(&key));
/// # Ok::<(), hoga_core::Error>(())
/// ```
pub struct SharedRegistry<T: 'static> {
    entries: Mutex<HashMap<SharedKey, Weak<Registered<T>>>>,
}

impl<T: 'static> SharedRegistry<T> {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Returns the state registered under `key` if it is still alive; otherwise creates one
    /// with `make`, registers it and returns it.
    ///
    /// `make` is called while the registry is locked. It must not use the same registry.
    pub fn get_or_insert_with(
        &'static self,
        key: &SharedKey,
        make: impl FnOnce() -> T,
    ) -> Arc<Registered<T>> {
        let mut entries = self.lock();
        if let Some(existing) = entries.get(key).and_then(Weak::upgrade) {
            return existing;
        }
        let created = Arc::new(Registered {
            value: make(),
            home: Some((self, key.clone())),
        });
        entries.insert(key.clone(), Arc::downgrade(&created));
        created
    }

    /// Returns whether the registry has an entry for `key`.
    #[must_use]
    pub fn contains(&self, key: &SharedKey) -> bool {
        self.lock().contains_key(key)
    }

    /// Removes the entry of a dropped state. If a new state has been registered under the
    /// same name in the meantime, that entry is alive and is left untouched.
    fn forget(&self, key: &SharedKey) {
        let mut entries = self.lock();
        if entries
            .get(key)
            .is_some_and(|entry| entry.strong_count() == 0)
        {
            entries.remove(key);
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<SharedKey, Weak<Registered<T>>>> {
        // Inserting and removing an entry each complete in one step, so the contents are
        // still usable even if a thread panicked while holding the lock.
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: 'static> Default for SharedRegistry<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static> fmt::Debug for SharedRegistry<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedRegistry")
            .field("entries", &self.lock().len())
            .finish()
    }
}

/// A state held in a registry. When dropped, it removes its own entry from the registry.
///
/// The inner value is reached through [`Deref`].
pub struct Registered<T: 'static> {
    value: T,
    home: Option<(&'static SharedRegistry<T>, SharedKey)>,
}

impl<T: 'static> Registered<T> {
    /// Creates a state that is in no registry, for when the state must not be shared with
    /// anyone.
    #[must_use]
    pub fn unregistered(value: T) -> Arc<Self> {
        Arc::new(Self { value, home: None })
    }
}

impl<T: 'static> Deref for Registered<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: 'static> Drop for Registered<T> {
    fn drop(&mut self) {
        if let Some((registry, key)) = &self.home {
            registry.forget(key);
        }
    }
}

impl<T: fmt::Debug + 'static> fmt::Debug for Registered<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.value, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Secret;

    fn key(app_key: &str) -> SharedKey {
        let token_key = TokenKey::new("kis", "paper", &Secret::new(app_key)).unwrap();
        SharedKey::new(&token_key, "https://example.invalid")
    }

    fn registry<T: 'static>() -> &'static SharedRegistry<T> {
        Box::leak(Box::new(SharedRegistry::new()))
    }

    #[test]
    fn the_same_key_yields_the_same_state_while_it_is_alive() {
        let registry = registry();
        let key = key("a");

        let first = registry.get_or_insert_with(&key, || 1);
        let second = registry.get_or_insert_with(&key, || 2);
        let other = registry.get_or_insert_with(&self::key("b"), || 3);

        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!((**first, **other), (1, 3));
    }

    #[test]
    fn a_released_state_is_replaced_by_a_new_one() {
        let registry = registry();
        let key = key("a");

        drop(registry.get_or_insert_with(&key, || 1));
        let fresh = registry.get_or_insert_with(&key, || 2);

        assert_eq!(**fresh, 2);
    }

    #[test]
    fn the_entry_goes_away_with_the_last_user() {
        let registry = registry();
        let key = key("a");

        let one = registry.get_or_insert_with(&key, || 7);
        let two = Arc::clone(&one);
        drop(one);
        assert!(registry.contains(&key), "there is still a user");

        drop(two);
        assert!(!registry.contains(&key));
    }

    #[test]
    fn a_dying_entry_does_not_remove_its_successor() {
        let registry = registry();
        let key = key("a");

        let old = registry.get_or_insert_with(&key, || 1);
        // Imitates a new entry arriving while only a weak reference to the old one remains,
        // without the old one having gone through the registry's cleanup.
        let weak = Arc::downgrade(&old);
        drop(old);
        assert!(weak.upgrade().is_none());
        let new = registry.get_or_insert_with(&key, || 2);
        registry.forget(&key);

        assert!(registry.contains(&key));
        assert_eq!(**new, 2);
    }

    #[test]
    fn unregistered_state_touches_no_registry() {
        let state = Registered::unregistered(5);

        assert_eq!(**state, 5);
        drop(state);
    }

    #[test]
    fn debug_output_of_a_key_has_no_app_key() {
        let app_key = "PSabcdefghijklmnopqrstuvwxyz012345";

        let text = format!("{:?}", key(app_key));

        assert!(!text.contains(app_key), "{text}");
    }
}
