# 회로도 단자 정렬과 선 펴기 실험

2026-12-09 · [#157](https://github.com/litzio/litzsim/issues/157) · 상태 **소유자 결정 대기** · 기준 [2c0970a8d7353521fc60580ce9b9dae2f842ac4c](https://github.com/litzio/litzsim/commit/2c0970a8d7353521fc60580ce9b9dae2f842ac4c) · 실험 [`spike/157-tidy-straighten`의 `7f1661742cb151e988909b2fc44a1f8fc879cede`](https://github.com/litzio/litzsim/commit/7f1661742cb151e988909b2fc44a1f8fc879cede).

## 문제

[첫 실험](2026-12-09-control-auto-arrange.md)은 제어 블록을 층으로 재배치했다. 블록이 원래 이웃과 멀어졌고 새 배선 실패가 생겼다. 이번에는 이미 놓인 소자의 방향과 대략적인 위치를 보존하면서 작은 단자 어긋남을 바로잡으면 기존 배선기로 꺾임을 얼마나 줄일 수 있는지 확인했다.

## 꺾임이 생긴 곳

`layout --json`의 선분을 파일 네트별로 이어 두 선분이 직각으로 만나는 점을 셌다. 갈라지는 가지에서는 꺾임의 양쪽에서 배선 거리가 가장 가까운 단자를 하나씩 골랐다. 둘 중 하나가 라벨이면 라벨 연결로 세었다. 라벨에서는 태그의 긴 축, 다른 소자에서는 리드 방향을 비교했다. 두 단자의 축이 같으면 축에 수직인 간격을 격자로 재었다. 표의 다섯 값은 차례로 0격자, 1격자, 2격자, 3격자 이상, 서로 다른 축이다. 이 분류는 실제 꺾임 수와 합계가 일치한다. 가까운 단자쌍은 꺾임의 위치를 설명하는 데 쓰며, 소자를 옮기면 그 꺾임이 사라지는지는 재배선 결과로 판정한다.

| 입력 | 신호선 | 전기선 | 라벨 연결¹ | 단자 어긋남 전 | 1–2격자·이동 가능² 전 | 1–2격자 전기선 전 | 단자 어긋남 후 | 1–2격자·이동 가능² 후 |
| --- | ---: | ---: | ---: | --- | ---: | ---: | --- | ---: |
| `pfc` | 58 | 14 | 0 | 1 / 1 / 0 / 60 / 10 | 1 | 0 | 1 / 0 / 0 / 60 / 9 | 0 |
| `clllc-current-loop` | 5 | 21 | 0 | 0 / 0 / 1 / 17 / 8 | 1 | 0 | 0 / 0 / 1 / 17 / 8 | 1 |
| `buck-dual-loop` | 5 | 2 | 0 | 0 / 0 / 0 / 4 / 3 | 0 | 0 | 0 / 0 / 0 / 4 / 3 | 0 |
| `three-phase-dq` | 7 | 10 | 0 | 3 / 4 / 0 / 0 / 10 | 4 | 0 | 3 / 4 / 0 / 0 / 10 | 4 |
| `clarke-park` | 7 | 0 | 0 | 4 / 0 / 2 / 1 / 0 | 2 | 0 | 4 / 0 / 0 / 1 / 0 | 0 |
| `control-signals` | 4 | 0 | 0 | 0 / 0 / 2 / 0 / 2 | 2 | 0 | 0 / 0 / 0 / 0 / 2 | 0 |
| 소유자가 준 97개 소자 회로 (원래 배치) | 136 | 34 | 0 | 11 / 18 / 3 / 64 / 74 | 20 | 1 | 11 / 9 / 3 / 62 / 74 | 11 |
| 소유자가 준 97개 소자 회로 (비서 정리본) | 151 | 18 | 73 | 13 / 35 / 7 / 39 / 75 | 42 | 0 | 17 / 18 / 4 / 39 / 73 | 22 |

¹ 신호선·전기선 합계에 이미 들어 있다. ² 가까운 두 단자 중 하나 이상을 신호 블록 또는 라벨과 함께 옮길 수 있는 꺾임이다.

8개 입력의 시작 도면에서 전기선 꺾임 99개 중 가까운 단자가 1–2격자 어긋난 곳은 1개였다. 전력부의 자리를 유지하면서 작은 어긋남을 대상으로 삼기 위해 전력 소자와 센서·게이트 소자를 고정했다.

## 실험 방법

1. 실제 단자가 모두 신호 입력·출력인 블록과 기존 네트 라벨을 소자 ID 오름차순으로 한 번씩 본다. 회전과 반전은 유지한다. 현재 도면에 선분이 있는 같은 파일 네트의 다른 소자 단자 중 리드 또는 태그 축이 같고, 축에 수직인 간격이 1–2격자이며 축 방향으로 떨어져 있는 단자를 찾아 이동 후보로 삼는다. 한 축으로만 옮긴다.
2. 같은 위치 후보는 하나로 합친다. 이동 거리가 짧은 후보부터 시험하고, 같으면 x 이동을 y 이동보다, 음의 방향을 양의 방향보다 먼저 본다. 후보가 옮기는 소자에 달린 수동 꺾임점만 후보 파일에서 지운다. 현재 배선기로 도면 전체를 다시 계산한다.
3. 직전 도면과 비교해 교차·꺾임·길이·겹침·기호 관통·전체 진단이 모두 같거나 줄어야 하고, 꺾임 또는 길이 중 하나 이상은 줄어야 한다. 라벨 수는 같아야 한다. 진단 코드와 두 대상이 같은 항목별 발생 수도 늘 수 없다. 합격한 첫 후보를 받아들이고 다음 소자로 이동한다. 합격한 후보가 없으면 그 소자의 자리와 수동 꺾임점을 보존한다.
4. Rust 코어에 실험 모듈을 두고 `litzsim _tidy-straighten FILE`로 실행했다. 입력 파일은 읽기 전용으로 열고 별도 결과를 만든다. 파일 형식, 일반 CLI 응답, 배선기와 플러그인 화면에는 기존 코드를 사용했다.

## 전후 수치

원본과 결과를 각각 `litzsim layout FILE --json`으로 검증했다. 거리와 길이의 단위는 격자다. 수동 꺾임점을 제거한 사례는 0건이다. 경로 변경은 파일 네트별로 순서를 제거한 선분 끝점 집합의 차이다.

시간은 Windows, Ryzen 5 5600X, GNU Rust Release에서 첫 호출 이후 9회 중앙값이다. 코어 시간에는 입력 파싱·검증, 후보 탐색과 전체 재배선이 들어간다. CLI 왕복에는 프로세스 기동, 파일 읽기, JSON 직렬화, 출력 수신과 파싱까지 들어간다. 두 시간 모두 그림 생성과 결과 파일 기록은 제외한다. 실제 편집기의 단추 반응은 측정하지 않았다.

| 입력 | 교차 | 꺾임 | 길이 | 겹침 | 기호 관통 | issues | 배선 실패 | 라벨 | 이동 수 / 그중 라벨 | 이동 거리 합 | 후보 수 | 코어 ms | CLI 왕복 ms | 경로 변경 신호 / 전기 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `pfc` | 80 → 80 | 72 → 70 | 1,429 → 1,424 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 1 / 0 | 1 | 2 | 145.9 | 166.5 | 4 / 0 |
| `clllc-current-loop` | 8 → 8 | 26 → 26 | 403 → 403 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 8 → 8 | 0 / 0 | 0 | 2 | 23.5 | 38.3 | 0 / 0 |
| `buck-dual-loop` | 3 → 3 | 7 → 7 | 156 → 156 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 / 0 | 0 | 0 | 2.4 | 15.5 | 0 / 0 |
| `three-phase-dq` | 9 → 9 | 17 → 17 | 204 → 204 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 / 0 | 0 | 2 | 8.0 | 20.4 | 0 / 0 |
| `clarke-park` | 2 → 2 | 7 → 5 | 83 → 79 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 2 / 0 | 4 | 2 | 3.0 | 15.7 | 2 / 0 |
| `control-signals` | 0 → 0 | 4 → 2 | 26 → 22 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 2 / 0 | 4 | 2 | 1.6 | 12.9 | 2 / 0 |
| 소유자가 준 97개 소자 회로 (원래 배치) | 135 → 135 | 170 → 159 | 3,119 → 3,116 | 0 → 0 | 0 → 0 | 3 → 3 | 3 → 3 | 0 → 0 | 7 / 0 | 8 | 22 | 4,248.6 | 4,261.7 | 17 / 0 |
| 소유자가 준 97개 소자 회로 (비서 정리본) | 14 → 14 | 169 → 151 | 1,730 → 1,717 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 47 → 47 | 14 / 5 | 16 | 37 | 3,571.4 | 3,583.6 | 26 / 0 |

8개 입력에서 기준선과 비교해 증가한 품질 지표나 새 진단이 없었다. `inspect --json`의 `resolvedPinNets`와 문서의 `parts`·`nets`·`simulation`·`variables`가 모두 일치했다. 원문 JSON은 `layout`·`bends` 밖의 필드가 같았고, 작업 전후 원본 파일의 SHA-256도 같았다. 이동을 채택하지 않은 세 입력은 입력과 결과의 JSON 전체가 같았다.

## 예제 전후 그림

배치 결과를 그린 그림이고 실제 화면 캡처가 아니다. `layout --json`의 기호, 표기, 배선과 교차 반원을 SVG로 그려 PNG로 바꿨다. 입력별로 전후에 같은 범위와 배율을 사용했다. 파란색은 신호선이다.

| 예제 | 전 | 후 |
| --- | --- | --- |
| PFC | [![PFC 전](../reviews/assets/157-tidy-straighten/pfc.before.png)](../reviews/assets/157-tidy-straighten/pfc.before.png) | [![PFC 후](../reviews/assets/157-tidy-straighten/pfc.after.png)](../reviews/assets/157-tidy-straighten/pfc.after.png) |
| CLLLC 전류 루프 | [![CLLLC 전류 루프 전](../reviews/assets/157-tidy-straighten/clllc-current-loop.before.png)](../reviews/assets/157-tidy-straighten/clllc-current-loop.before.png) | [![CLLLC 전류 루프 후](../reviews/assets/157-tidy-straighten/clllc-current-loop.after.png)](../reviews/assets/157-tidy-straighten/clllc-current-loop.after.png) |
| 이중 루프 벅 | [![이중 루프 벅 전](../reviews/assets/157-tidy-straighten/buck-dual-loop.before.png)](../reviews/assets/157-tidy-straighten/buck-dual-loop.before.png) | [![이중 루프 벅 후](../reviews/assets/157-tidy-straighten/buck-dual-loop.after.png)](../reviews/assets/157-tidy-straighten/buck-dual-loop.after.png) |
| 3상 dq | [![3상 dq 전](../reviews/assets/157-tidy-straighten/three-phase-dq.before.png)](../reviews/assets/157-tidy-straighten/three-phase-dq.before.png) | [![3상 dq 후](../reviews/assets/157-tidy-straighten/three-phase-dq.after.png)](../reviews/assets/157-tidy-straighten/three-phase-dq.after.png) |
| 클라크·파크 변환 | [![클라크·파크 변환 전](../reviews/assets/157-tidy-straighten/clarke-park.before.png)](../reviews/assets/157-tidy-straighten/clarke-park.before.png) | [![클라크·파크 변환 후](../reviews/assets/157-tidy-straighten/clarke-park.after.png)](../reviews/assets/157-tidy-straighten/clarke-park.after.png) |
| 제어 신호 | [![제어 신호 전](../reviews/assets/157-tidy-straighten/control-signals.before.png)](../reviews/assets/157-tidy-straighten/control-signals.before.png) | [![제어 신호 후](../reviews/assets/157-tidy-straighten/control-signals.after.png)](../reviews/assets/157-tidy-straighten/control-signals.after.png) |
| PFC 확대 | [![PFC 확대 전](../reviews/assets/157-tidy-straighten/pfc.zoom.before.png)](../reviews/assets/157-tidy-straighten/pfc.zoom.before.png) | [![PFC 확대 후](../reviews/assets/157-tidy-straighten/pfc.zoom.after.png)](../reviews/assets/157-tidy-straighten/pfc.zoom.after.png) |

- **PFC.** 아래쪽 PI에서 곱셈기로 가는 선이 곧아졌다. 하단을 길게 돌아가는 신호선도 한 행 위로 바뀌어, 기호 하나의 이동이 그 단자에 연결되지 않은 배선에도 영향을 준 것이 보인다. 비교기가 밀집한 가운데는 거의 그대로다.
- **CLLLC 전류 루프·이중 루프 벅·3상 dq.** 전후 그림이 같다. CLLLC에는 짧은 후보가 있었지만 기존 게이트 라벨의 직선 연결과 전력부를 포함해 다시 평가한 결과 채택된 후보가 없었다. 벅은 이미 주요 제어가 같은 행에 있고 짧은 후보가 없었다. 3상 dq에서도 후보가 모두 탈락해 센서에서 변환기로 이어지는 기존 우회가 남았다.
- **클라크·파크 변환.** 첫 블록의 세 입력이 평행으로 정리됐다. 지령 기호 세 개의 테두리가 맞닿아 한 묶음처럼 보이고, 이름과 값이 양옆으로 흩어졌다. 양의 면적을 가진 겹침이 없어서 `overlapCount`는 0이다.
- **제어 신호.** 상수와 계단 지령이 각 합산기로 곧게 이어진다. 계단 지령이 첫 합산기의 바로 위 같은 열로 내려와 기호와 이름 사이 여백이 줄었다.

## 남은 꺾임과 제품화 시 검토할 점

이동은 같은 축의 작은 어긋남 한 곳을 줄인다. 큰 행·열 차이, 가로 리드와 세로 리드를 잇는 연결, 이미 같은 행인데 다른 기호나 배선을 돌아가는 연결은 이 조건으로 펴기 어렵다. 클라크·파크 변환에는 위상각 분기와 수동 꺾임점을 가진 네트가 남아 있다. 한 블록을 옮기면 여러 단자가 함께 움직이므로 한 가지의 직선화와 다른 가지의 길이·교차가 충돌할 수 있다. 전체 배선을 다시 계산하는 비용과 탐색 순서가 결과에 영향을 준다.

코어 편집 연산 이름은 `tidyStraighten`, 입력은 `{"op":"tidyStraighten","partIds":[...]}`을 후보로 둔다. `partIds`를 지정하면 선택한 소자만 이동 후보로 삼는 형태다. GUI와 CLI·비서가 같은 코어 연산을 호출하고, 변경 미리보기와 한 번에 되돌리기를 제공하는 계약을 검토할 수 있다. 도면 품질 계수와 별도로 기호·표기 사이 최소 여백을 확인할 방법, 선택 밖 배선이 달라지는 정도, 큰 도면에서의 응답 시간을 확인할 필요가 있다.

8개 입력에서 첫 구현을 한 번 평가했다. 후보 순서나 이동 한도를 바꾸는 추가 실험, 실제 편집기 조작과 렌더링, 사용자 검토, 해석 파형 대조, 다른 도면에서의 실행 시간과 품질은 미확인이다.
