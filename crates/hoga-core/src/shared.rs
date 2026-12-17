//! 같은 키를 쓰는 클라이언트가 함께 쓰는 상태의 등록부 (ADR-0009).
//!
//! 제한기와 토큰 발급 상태가 이 등록부로 공유된다. 등록부는 상태를 약한 참조로 들고
//! 있어서, 그 상태를 쓰는 쪽이 모두 해제되면 상태도 해제되고 등록부의 항목도 지워진다.

use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use crate::token::TokenKey;

/// 공유 상태 한 벌을 가리키는 이름.
///
/// 증권사, 환경, 앱 키의 지문, 접속 주소로 이루어진다. 넷 중 하나라도 다르면 다른
/// 이름이다. 비밀값을 담지 않는다.
///
/// 접속 주소가 들어가는 것은, 주소를 바꿔 가짜 서버에 붙는 테스트가 실제 서버용 상태와
/// 섞이지 않게 하기 위해서다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SharedKey {
    token_key: TokenKey,
    base_url: String,
}

impl SharedKey {
    /// 토큰의 이름과 접속 주소로 이름을 만든다.
    ///
    /// 접속 주소는 글자 그대로 비교한다. 같은 서버는 항상 같은 표기로 넘겨야 한다.
    #[must_use]
    pub fn new(token_key: &TokenKey, base_url: &str) -> Self {
        Self {
            token_key: token_key.clone(),
            base_url: base_url.to_owned(),
        }
    }

    /// 토큰의 이름.
    #[must_use]
    pub fn token_key(&self) -> &TokenKey {
        &self.token_key
    }
}

/// 이름과 공유 상태를 잇는 등록부.
///
/// 증권사 구현이 프로세스 전역 `static`으로 하나씩 두고 쓴다. 돌려받은 상태를 쓰는 쪽이
/// 모두 해제되면 등록부의 항목도 저절로 지워진다. 따로 정리할 일은 없다.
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
    /// 빈 등록부.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// 그 이름의 상태가 살아 있으면 그것을, 없으면 `make`로 만들어 등록한 것을 돌려준다.
    ///
    /// `make`는 등록부를 잠근 채 불린다. 그 안에서 같은 등록부를 다시 쓰면 안 된다.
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

    /// 그 이름의 항목이 등록부에 있는지.
    #[must_use]
    pub fn contains(&self, key: &SharedKey) -> bool {
        self.lock().contains_key(key)
    }

    /// 해제된 상태의 항목을 지운다. 그사이 같은 이름으로 새 상태가 등록됐다면 그 항목은
    /// 살아 있으므로 건드리지 않는다.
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
        // 항목을 넣고 빼는 일은 한 번에 끝나므로, 잠근 채 패닉한 스레드가 있었어도
        // 내용은 그대로 쓸 수 있다.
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

/// 등록부에 든 상태. 해제되면 등록부에서 자기 항목을 지운다.
///
/// [`Deref`]로 안의 값을 쓴다.
pub struct Registered<T: 'static> {
    value: T,
    home: Option<(&'static SharedRegistry<T>, SharedKey)>,
}

impl<T: 'static> Registered<T> {
    /// 어느 등록부에도 들지 않은 상태. 누구와도 공유하지 않는 상태가 필요할 때 쓴다.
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
        assert!(registry.contains(&key), "아직 쓰는 쪽이 있다");

        drop(two);
        assert!(!registry.contains(&key));
    }

    #[test]
    fn a_dying_entry_does_not_remove_its_successor() {
        let registry = registry();
        let key = key("a");

        let old = registry.get_or_insert_with(&key, || 1);
        // 등록부를 거치지 않고 약한 참조만 남긴 채 새 항목이 들어온 상황을 흉내 낸다.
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
