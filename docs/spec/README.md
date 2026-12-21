# 명세

기능이 어떻게 동작해야 하는지를 구현 전에 적습니다. 명세는 구현과 테스트의 기준입니다.

## 규칙

1. 공개 동작은 명세가 먼저입니다. 명세에 없는 동작을 구현하지 않습니다.
2. 동작을 바꾸는 변경은 명세를 같은 커밋에서 고칩니다.
3. 요구 사항마다 식별자를 붙입니다(예: `KIS-AUTH-3`). 테스트는 이름이나 주석으로 자신이 검증하는 식별자를 가리킵니다.
4. 요구 사항은 검사할 수 있게 씁니다. "빠르게", "적절히" 같은 말 대신 조건과 결과를 적습니다.
5. 이유는 적지 않고 ADR을 링크합니다. 증권사의 사실은 `docs/brokers/`를 링크합니다.
6. 식별자는 다시 쓰지 않습니다. 요구 사항을 없애면 식별자도 함께 사라집니다.

## 파일 이름

`증권사-기능.md` 형식입니다(예: `kis-auth.md`, `kis-realtime.md`). 증권사와 무관한 것은 `core-기능.md`입니다(예: `core-rate-limiter.md`).

## 양식

```markdown
# 기능 이름

- 상태: 초안 | 확정 | 구현됨
- 관련 ADR: ADR-NNNN
- 증권사 사실: docs/brokers/...

## 범위

이 명세가 다루는 것과 다루지 않는 것.

## 공개 API

타입과 함수의 시그니처 스케치.

## 요구 사항

- **XXX-1**: 조건이 주어지면 결과가 이렇다.
- **XXX-2**: ...

## 오류

어떤 상황에서 어떤 오류 분류가 나오는가.

## 경계 조건

빈 입력, 한도, 시간 경계, 동시 호출, 중단.

## 열린 질문

구현 전에 답해야 하는 것. 상태가 `확정`이면 이 절은 비어 있어야 한다.
```

## 목록

| 명세 | 상태 |
|---|---|
| [kis-auth.md](kis-auth.md) | 초안 |
| [kis-http.md](kis-http.md) | 초안 |
| [kis-client.md](kis-client.md) | 초안 |
| [kis-quote.md](kis-quote.md) | 초안 |
| [kis-order-book.md](kis-order-book.md) | 초안 |
| [kis-candle.md](kis-candle.md) | 초안 |
| [core-types.md](core-types.md) | 초안 |
| [core-rate-limiter.md](core-rate-limiter.md) | 초안 |
| [kis-portfolio.md](kis-portfolio.md) | 초안 |
| [kis-order.md](kis-order.md) | 초안 |
| [core-token-store.md](core-token-store.md) | 구현됨 |
| [core-mode.md](core-mode.md) | 구현됨 |
| [core-error.md](core-error.md) | 구현됨 |
| [core-retry.md](core-retry.md) | 구현됨 |
