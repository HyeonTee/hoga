# 결정 기록 (ADR)

되돌리기 어렵거나, 나중에 "왜 이렇게 했지?"라는 질문이 나올 결정을 기록합니다.

## 규칙

1. 파일 이름은 `NNNN-영문-요약.md`이고 번호는 순서대로 매깁니다. 번호는 다시 쓰지 않습니다.
2. 새 ADR은 [`template.md`](template.md)를 복사해 씁니다.
3. 채택된 ADR의 결정 내용은 고치지 않습니다. 결정이 바뀌면 새 ADR을 쓰고, 옛 ADR의 상태를 `대체됨 (ADR-NNNN)`으로 바꿉니다. 오탈자와 링크 수정은 예외입니다.
4. "열린 질문"은 답이 정해지면 해당 ADR에서 지우고, 답은 명세나 새 ADR에 적습니다.
5. ADR을 추가하면 아래 목록에도 추가합니다.

## 상태

- `제안`: 논의 중이며 아직 따르지 않아도 됩니다.
- `채택`: 따라야 합니다.
- `대체됨 (ADR-NNNN)`: 더 이상 유효하지 않습니다.
- `폐기`: 대체 없이 철회했습니다.

## 목록

| 번호 | 제목 | 상태 |
|---|---|---|
| [0001](0001-record-decisions-in-repo.md) | 결정과 명세를 저장소 안에 기록한다 | 채택 |
| [0002](0002-extract-abstraction-from-implementations.md) | 공통 인터페이스는 두 구현에서 추출한다 | 채택 |
| [0003](0003-capability-traits.md) | 공통 인터페이스를 기능별 trait으로 나눈다 | 채택 |
| [0004](0004-separate-symbol-and-venue.md) | 종목과 거래소를 분리한다 | 채택 |
| [0005](0005-decimal-types-for-money.md) | 가격·수량·금액은 십진 newtype으로 다룬다 | 채택 |
| [0006](0006-paper-default-explicit-live-orders.md) | 모의투자가 기본값이고 실전 주문 권한은 타입으로 표현한다 | 채택 |
| [0007](0007-never-resend-orders.md) | 주문은 다시 보내지 않고, 결과 불명을 거부와 구분한다 | 채택 |
| [0008](0008-token-cache.md) | 토큰은 메모리에 캐시하고 파일 저장은 선택 사항으로 둔다 | 채택 |
| [0009](0009-rate-limiter.md) | rate limiter를 내장하고 프로세스 안에서 키별로 공유한다 | 채택 |
| [0010](0010-error-model.md) | 오류는 공통 분류와 증권사 원본을 함께 담는다 | 채택 |
| [0011](0011-secret-handling.md) | 비밀값과 계좌번호는 타입으로 가린다 | 채택 |
| [0012](0012-tokio-and-rustls.md) | tokio만 지원하고 TLS는 rustls를 기본으로 쓴다 | 채택 |
| [0013](0013-dual-license.md) | MIT OR Apache-2.0으로 배포한다 | 채택 |
