# 제어 블록 자동 배치 실험

2026-12-09 · [#157](https://github.com/litzio/litzsim/issues/157) · 상태 **소유자 결정 대기** · 기준 [#481의 head `d263b3f`](https://github.com/litzio/litzsim/pull/481) · 실험 [`spike/157-control-auto-arrange`의 `a4b9e74b85905aef8045c2549b2c09286af4c74f`](https://github.com/litzio/litzsim/commit/a4b9e74b85905aef8045c2549b2c09286af4c74f).

## 문제

복잡한 회로에서 비서가 각 소자의 좌표를 직접 정하면 전력 흐름과 제어 루프를 따라가기 어렵다. #481은 배치 관례와 도면 품질 요약을 제공했다. 이번에는 연결을 바탕으로 코어가 제어 블록의 좌표를 계산했을 때 기존 배선기로 읽을 만한 도면이 나오는지 확인했다.

## 실험 방법

1. **이동 대상.** 코어가 해석한 실제 단자가 모두 신호 입력 또는 출력인 소자만 옮겼다. 전류·전압 센서의 측정 단자와 NMOS의 드레인·소스는 전기 단자여서 센서와 스위치 전체를 고정했다. 위상각을 출력하는 사인 전압원도 같은 기준으로 고정했다. 전압 프로브와 기존 네트 라벨은 별도 단자 종류여서 고정했다.
2. **층 배정.** 라벨 병합을 반영한 네트에서 이동 대상인 출력과 입력을 연결했다. 분기 신호는 수신 블록마다 간선을 만들었다. 깊이 우선 탐색에서 진행 중인 조상으로 향하는 간선을 층 배정에서 제외하고, 나머지 간선의 최장 선행 경로 깊이로 층을 정했다. 제외한 간선은 실제 파일의 연결과 배선기에 그대로 들어간다. 전력단을 거쳐 닫히는 제어 루프는 이 그래프에서 끊겨 있다.
3. **층 안 순서.** 여러 층을 건너는 간선에 가상 점을 넣고, 원래 높이 순서를 시작점으로 삼았다. 왼쪽부터 오른쪽까지, 다시 오른쪽부터 왼쪽까지 각각 두 번 훑으며 이웃 층의 순서와 단자 높이를 평균한 위치로 정렬했다. 이 단계가 줄이려는 것은 인접 층 사이의 그래프 간선 교차다. 최종 직교 배선의 교차는 아래 표에서 별도로 쟀다.
4. **좌표 배정.** 연결 성분을 위아래로 쌓았다. 고정 기호가 있으면 그 아래에서 시작한다. 층 간 가로 간격은 기본 5격자이며, 단자가 좌우로 더 넓은 블록에 맞춰 늘린다. 기본 방향으로 돌려놓고 선행 단자와 높이가 맞도록 세로 좌표를 정하되, 같은 층에서 블록 간격은 확보한다. 옮긴 소자의 단자에 직접 달린 수동 꺾임점은 제거하고 기존 코어 배선기로 도면을 다시 계산했다.

포트가 있는 층 배치의 참고 구현으로 ELK Layered를 확인했다. 실험은 Rust로 직접 구현했다. 코어가 Litzio나 JavaScript 실행 환경 없이 돌아가고, 현재 배선기를 그대로 사용한 결과를 볼 수 있기 때문이다. elkjs를 포함한 외부 엔진의 배치 품질은 비교하지 않았다. [ELK Layered](https://eclipse.dev/elk/reference/algorithms/org-eclipse-elk-layered.html) · [elkjs](https://github.com/kieler/elkjs)

## 전후 수치

원래 파일과 별도 결과 파일에 각각 `litzsim layout FILE --json`을 실행했다. 전→후 수치를 표시했다. 배선 길이의 단위는 격자다. 이 표의 `issues`는 모두 `routeFailed`였으며, 배선 실패로 빠진 가지는 교차·꺾임·길이에 집계되지 않는다.

배치 시간은 Windows, Ryzen 5 5600X, GNU Rust Release CLI에서 첫 실행 이후 9회 중앙값이다. 연결 확인, 좌표 계산, 편집 결과 생성을 포함한다. 파일 읽기, 입력 파싱·검증, 프로세스 시작, JSON 출력, 배선 및 그림 생성은 제외한다.

| 입력 | 이동 소자 | 교차 | 꺾임 | 길이 | 겹침 | 기호 관통 | 라벨 | issues | 배치 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `pfc` | 21 | 80 → 78 | 72 → 61 | 1,429 → 1,709 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 1 | 277 |
| `clllc-current-loop` | 6 | 8 → 20 | 26 → 35 | 403 → 518 | 0 → 0 | 0 → 0 | 8 → 8 | 0 → 0 | 317 |
| `buck-dual-loop` | 10 | 3 → 7 | 7 → 15 | 156 → 297 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 170 |
| `three-phase-dq` | 3 | 9 → 12 | 17 → 28 | 204 → 327 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 2 | 139 |
| `clarke-park` | 8 | 2 → 2 | 7 → 13 | 83 → 75 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 1 | 99 |
| `control-signals` | 7 | 0 → 0 | 4 → 4 | 26 → 33 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 99 |
| 소유자가 준 97개 소자 회로 (원본) | 66 | 135 → 118 | 170 → 140 | 3,119 → 2,648 | 0 → 0 | 0 → 0 | 0 → 0 | 3 → 10 | 693 |
| 소유자가 준 97개 소자 회로 (정리본) | 66 | 14 → 126 | 169 → 142 | 1,730 → 4,561 | 0 → 0 | 0 → 0 | 47 → 47 | 0 → 20 | 727 |

8개 입력에서 `inspect --json`의 `resolvedPinNets`·`parts`·`simulation`·`variables`가 일치했다. 원문 JSON의 `layout`·`bends` 밖 값과 원본 파일의 해시도 일치했다. 움직인 소자는 모두 신호 단자만 가지고 있었다. 수동 꺾임점은 `clarke-park`의 이동 소자에서 하나 제거했다. 표의 8개 입력에서는 층 배정에서 제외한 간선이 0개였다. 별도 확인한 `integrator-oscillator`에서는 되먹임 간선 하나를 층 배정에서 제외했다.

## 예제 그림과 관찰

배치 결과를 그린 그림이고 실제 화면 캡처가 아니다. `layout --json`의 배선, 교차 반원, 기호 획과 표기를 SVG로 그려 PNG로 변환했다. 파란색은 신호선이다. 그림을 클릭하면 원본 크기로 볼 수 있다.

| 예제 | 전 | 후 |
| --- | --- | --- |
| PFC | [![PFC 배치 전](../reviews/assets/157-control-auto-arrange/pfc.before.png)](../reviews/assets/157-control-auto-arrange/pfc.before.png) | [![PFC 배치 후](../reviews/assets/157-control-auto-arrange/pfc.after.png)](../reviews/assets/157-control-auto-arrange/pfc.after.png) |
| CLLLC 전류 루프 | [![CLLLC 배치 전](../reviews/assets/157-control-auto-arrange/clllc-current-loop.before.png)](../reviews/assets/157-control-auto-arrange/clllc-current-loop.before.png) | [![CLLLC 배치 후](../reviews/assets/157-control-auto-arrange/clllc-current-loop.after.png)](../reviews/assets/157-control-auto-arrange/clllc-current-loop.after.png) |
| 이중 루프 벅 | [![이중 루프 벅 배치 전](../reviews/assets/157-control-auto-arrange/buck-dual-loop.before.png)](../reviews/assets/157-control-auto-arrange/buck-dual-loop.before.png) | [![이중 루프 벅 배치 후](../reviews/assets/157-control-auto-arrange/buck-dual-loop.after.png)](../reviews/assets/157-control-auto-arrange/buck-dual-loop.after.png) |
| 3상 dq | [![3상 dq 배치 전](../reviews/assets/157-control-auto-arrange/three-phase-dq.before.png)](../reviews/assets/157-control-auto-arrange/three-phase-dq.before.png) | [![3상 dq 배치 후](../reviews/assets/157-control-auto-arrange/three-phase-dq.after.png)](../reviews/assets/157-control-auto-arrange/three-phase-dq.after.png) |
| 클라크·파크 변환 | [![클라크·파크 배치 전](../reviews/assets/157-control-auto-arrange/clarke-park.before.png)](../reviews/assets/157-control-auto-arrange/clarke-park.before.png) | [![클라크·파크 배치 후](../reviews/assets/157-control-auto-arrange/clarke-park.after.png)](../reviews/assets/157-control-auto-arrange/clarke-park.after.png) |
| 제어 신호 예제 | [![제어 신호 배치 전](../reviews/assets/157-control-auto-arrange/control-signals.before.png)](../reviews/assets/157-control-auto-arrange/control-signals.before.png) | [![제어 신호 배치 후](../reviews/assets/157-control-auto-arrange/control-signals.after.png)](../reviews/assets/157-control-auto-arrange/control-signals.after.png) |

- **PFC.** 일부 비교기와 선행 연산의 순서가 왼쪽에서 오른쪽으로 드러난다. 블록이 왼쪽 아래에 몰리면서 우측의 전력단으로 향하는 신호선이 길어졌다. 교차는 두 개 줄었지만 비교기로 가는 가지 하나가 빠졌다.
- **CLLLC 전류 루프.** 기존에는 PWM 출력과 고정 라벨이 같은 행에서 바로 연결됐다. 자동 배치 뒤에는 PWM이 아래로 내려가 네 출력이 기존 라벨 쪽으로 함께 돌아 올라갔다. 신호선끼리의 교차가 0에서 12로 늘었다.
- **이중 루프 벅.** 지령에서 두 PI와 PWM까지의 연산 순서가 보인다. 반면 스위치와 센서 가까이에 있던 블록이 멀어지면서 도면 가장자리를 두르는 긴 선이 늘었다.
- **3상 dq.** 클라크·파크 블록이 왼쪽 아래에 모였다. 오른쪽 위 두 상의 전기 가지에 `routeFailed`가 발생했다. 전기 소자의 좌표를 고정해도 배선기가 도면 전체를 다시 배선하기 때문에 전력선의 경로와 배선 성공 여부가 달라졌다.
- **클라크·파크 변환.** 가로로 이어지던 변환 블록들이 계단식으로 내려가며 배선이 돌아갔다. 전과 교차 수가 같지만 파크의 q 출력과 역파크의 q 입력 사이 선이 빠졌다.
- **제어 신호 예제.** 원래도 교차가 없는 예제다. 자동 배치 후에도 합산 이후 이득·리미터가 가로로 정렬되고 가지가 모두 보였다. 계단 지령이 왼쪽 첫 층으로 이동하면서 첫 구간이 길어졌다.

수작업 배치보다 읽기 어려워진 예제와 새 배선 실패가 확인돼 첫 구현에서 실험을 끝냈다.

## 제품화 시 검토할 점

코어 편집 연산 이름은 `arrange`를 후보로 두고, 입력 초안은 `{"op":"arrange","scope":"control","partIds":[...]}`로 둔다. `partIds`를 주면 선택한 제어 블록에 적용하고, 생략하면 전체 제어 영역을 후보로 삼는 형태다. 화면의 ‘정리’ 단추와 CLI·비서는 같은 코어 연산을 호출한다. 적용 전 현재 도면과 후보 도면을 비교하고, 배선에 실패한 가지가 생기면 적용을 보류하는 계약과 한 번에 되돌리는 방식도 검토 대상이다. 센서·게이트 단자와 라벨의 위치를 좌표 산정에 직접 반영하는 검증이 필요하다.

전력단의 전기 단자는 제어 단자처럼 출력→입력 역할로 연결 순서를 정할 수 없다. 전원과 부하 순서, 상단·귀환 레일, 직렬·병렬 가지, 공통 접지를 함께 판별해야 한다. 3상 dq처럼 제어 블록만 옮겨도 기존 전력선 배선이 실패하는 사례가 있어, 전력단으로 확대하기 전에 고정된 가지의 재배선 정책부터 확인할 필요가 있다.

미확인 범위는 실행 파형 일치, 실제 편집기 화면과 조작, 비서의 회로 생성 전후, 외부 엔진 대조, 전력단 소자 자동 배치다. 통계는 이 입력과 실행 조건에 한정된다.
