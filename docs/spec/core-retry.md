# 조회의 재시도 정책

- 상태: 구현됨
- 관련 ADR: ADR-0007, ADR-0010

## 범위

조회 요청을 다시 보낼 때의 횟수와 간격을 정하는 `RetryPolicy`를 다룹니다. 어느 오류에서 재시도하는지는 `Error::is_retryable`(CORE-ERROR-2)이, 실제로 다시 보내는 일은 각 증권사의 HTTP 명세(예: [kis-http](kis-http.md))가 다룹니다. 주문, 정정, 취소는 이 정책과 무관하게 다시 보내지 않습니다(ADR-0007).

KIS-HTTP-51, 52였던 요구 사항을 옮겨 왔습니다.

## 공개 API

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct RetryPolicy { /* 비공개 */ }

impl RetryPolicy {
    pub const fn none() -> Self;
    pub const fn with_max_attempts(self, max_attempts: NonZeroU32) -> Self;
    pub const fn with_base_delay(self, base_delay: Duration) -> Self;
    pub const fn with_max_delay(self, max_delay: Duration) -> Self;
    pub const fn max_attempts(&self) -> NonZeroU32;
    pub const fn base_delay(&self) -> Duration;
    pub const fn max_delay(&self) -> Duration;
    /// 무작위 값을 더하기 전의 간격.
    pub fn backoff(&self, failed_attempts: u32) -> Duration;
    /// 무작위 값을 더한 간격.
    pub fn delay(&self, failed_attempts: u32) -> Duration;
}

impl Default for RetryPolicy { /* CORE-RETRY-1 */ }
```

## 요구 사항

- **CORE-RETRY-1**: 기본 정책은 처음 한 번을 포함해 최대 3번, 간격 500ms에서 4초까지다. `none()`은 한 번만 보낸다.
- **CORE-RETRY-2**: `n`번 실패한 뒤의 간격(`backoff(n)`)은 `base_delay × 2^(n-1)`이며 `max_delay`를 넘지 않는다. `base_delay`가 `max_delay`보다 길면 간격은 늘 `max_delay`다. 계산은 넘치지 않는다.
- **CORE-RETRY-3**: `delay(n)`은 `backoff(n)`에 0~50%의 무작위 값을 더한 것이다. 여러 클라이언트의 재시도가 같은 순간에 몰리지 않게 하기 위해서이며, 암호학적 품질은 필요 없다.

## 열린 질문

- 기본값은 근거 없이 정한 값입니다. 장중에 호출 제한 거부가 얼마나 자주 나는지 측정한 뒤 조정합니다.
