# 결정 기록 (ADR)

되돌리기 어렵거나, 나중에 "왜 이렇게 했지?"라는 질문이 나올 결정을 기록합니다.

## 규칙

1. 파일 이름은 `NNNN-영문-요약.md`이고 번호는 순서대로 매깁니다. 번호는 다시 쓰지 않습니다.
2. 새 ADR은 [`template.md`](template.md)를 복사해 씁니다.
3. 채택된 ADR은 구현과 일치해야 합니다. 결정이 바뀌면 해당 ADR을 직접 고치고, 구현과 명세를 같은 커밋에서 함께 바꿉니다. ADR에는 현재 유효한 결정만 남기고, 바꾼 이유는 커밋 메시지에 적습니다.
4. 결정을 통째로 버리고 다른 ADR로 옮길 때만 옛 ADR의 상태를 `대체됨 (ADR-NNNN)`으로 바꿉니다.
5. "열린 질문"은 답이 정해지면 지우고, 답은 그 ADR의 결정이나 명세에 적습니다.
6. ADR을 추가하면 아래 목록에도 추가합니다.

## 상태

- `제안`: 논의 중이며 아직 따르지 않아도 됩니다.
- `채택`: 따라야 합니다.
- `대체됨 (ADR-NNNN)`: 더 이상 유효하지 않습니다.
- `폐기`: 대체 없이 철회했습니다.

## 목록

| 번호 | 제목 | 상태 |
|---|---|---|
| [0001](0001-record-decisions-in-repo.md) | 결정과 명세를 저장소 안에 기록한다 | 채택 |
| [0002](0002-extract-abstraction-from-implementations.md) | 기반 타입은 먼저 만들고, 공통 trait은 두 구현에서 추출한다 | 채택 |
| [0003](0003-capability-traits.md) | 공통 인터페이스를 기능별 trait으로 나눈다 | 채택 |
| [0004](0004-separate-symbol-and-venue.md) | 종목과 거래소를 분리한다 | 채택 |
| [0005](0005-decimal-types-for-money.md) | 가격·수량·금액은 십진 newtype으로 다룬다 | 채택 |
| [0006](0006-paper-default-explicit-live-orders.md) | 모의투자가 기본값이고 실전 주문 권한은 타입으로 표현한다 | 채택 |
| [0007](0007-never-resend-orders.md) | 주문은 다시 보내지 않고, 결과 불명을 거부와 구분한다 | 채택 |
| [0008](0008-token-cache.md) | 토큰을 캐시하고, 저장 방식은 사용자가 반드시 고른다 | 채택 |
| [0009](0009-rate-limiter.md) | rate limiter를 내장하고 프로세스 안에서 키별로 공유한다 | 채택 |
| [0010](0010-error-model.md) | 오류는 공통 분류와 증권사 원본을 함께 담는다 | 채택 |
| [0011](0011-secret-handling.md) | 비밀값과 계좌번호는 타입으로 가린다 | 채택 |
| [0012](0012-tokio-and-rustls.md) | tokio만 지원하고 TLS는 rustls를 기본으로 쓴다 | 채택 |
| [0013](0013-dual-license.md) | MIT OR Apache-2.0으로 배포한다 | 채택 |
| [0014](0014-reqwest-as-internal-http-client.md) | HTTP 클라이언트로 reqwest를 내부에서만 쓴다 | 채택 |
| [0015](0015-jiff-for-date-and-time.md) | 날짜와 시각은 jiff의 타입으로 다룬다 | 채택 |
| [0016](0016-crate-layout.md) | 크레이트를 hoga-core, 증권사별 크레이트, hoga로 나눈다 | 채택 |
