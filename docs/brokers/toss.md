# 토스증권

- 개발자 문서: <https://developers.tossinvest.com>
- OpenAPI 명세: <https://openapi.tossinvest.com/openapi-docs/latest/openapi.json>

v0.3 대상입니다. 아래는 지원 범위를 판단하려고 먼저 모은 것이며, 구현 전에 다시 확인해야 합니다. 확인 수준의 뜻은 [README](README.md)를 봅니다.

| 사실 | 값 | 확인 수준 | 확인일 | 출처 |
|---|---|---|---|---|
| 정식 출시 | 2026-08-13, 전체 고객 대상 | 2차 | 2026-12-17 | [아시아경제](https://view.asiae.co.kr/en/article/2026081310375054345) |
| 제공 범위 | 국내와 미국 주식의 시세, 종목 정보, 계좌, 주문을 하나의 API로 제공 | 2차 | 2026-12-17 | [아시아경제](https://view.asiae.co.kr/en/article/2026081310375054345) |
| 기계가 읽을 수 있는 명세 | OpenAPI JSON을 공개함 | 2차 | 2026-12-17 | 위 명세 링크 (내용은 아직 읽지 않음) |
| 인증 방식 | OAuth2 client credentials, 허용 IP 등록 필요 | 2차 | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/toss-securities-open-api-guide-2026) |
| 계좌 지정 방식 | 계좌 단위 호출에 `X-Tossinvest-Account` 헤더 | 2차 | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/toss-securities-open-api-guide-2026) |
| 실시간(WebSocket) 제공 여부 | 자료마다 다름. 제공한다는 글과 REST만 제공한다는 글이 함께 있음 | 미확인 | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/toss-open-api-websocket-realtime-2026) |
| 모의투자 제공 여부 | | 미확인 | | |
| 명세 파일의 재배포와 코드 생성 허용 조건 | | 미확인 | | |

## hoga에 주는 영향

- 실시간 제공 여부가 확정되지 않았으므로 `Realtime` 구현 여부는 v0.3 착수 때 정합니다(ADR-0003).
- 모의투자가 없다면 빌더에 `Paper` 모드가 없고 `.live()`를 호출해야 합니다(ADR-0006).
- OpenAPI 명세가 있으므로 README의 설계 원칙 5번(공식 명세에서 타입 생성)을 처음 적용할 후보입니다. 재배포 조건을 먼저 확인합니다(ADR-0013).
