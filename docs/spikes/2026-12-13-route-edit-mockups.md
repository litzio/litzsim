# 도면에서 배선 경로 고치기 시안

2026-12-13 · [이슈 #660](https://github.com/litzio/litzsim/issues/660) 1단계 · [배선 설계](2026-12-13-wire-routes-design.md#화면-제안과-시안-장면) · **소유자 결정(2026-12-13): 1가·2가·3가·4가**

**도선을 고른 뒤 원을 끌면 분기점, 사각형을 끌면 선분이 움직인다. 선 자체를 끌면 새 가지가 나온다.** 이 구분을 추천한다. 평소에는 도선과 접속점이 그대로 보이고, 선택한 뒤에도 손잡이 사이에서 새 가지를 시작할 수 있다. [화면 규칙](../ui-rules.md)에 따라 안내는 아래 한 줄에 두고 오른쪽 패널에 기능을 추가하지 않는다.

## 시험 조건

- LitzSim `9aa1ac8`의 Windows x64 GNU Release 플러그인 사본을 Litzio `origin/master` [d0612d3d1](https://github.com/litzio/litzio/commit/d0612d3d11340bd63ed8b93cab74efed12bc68b4)의 별도 작업 트리에서 띄운 Vite Host에 설치했다. SDK 0.55.0, 격리된 Host 데이터와 브라우저 프로필을 사용했다.
- Windows Edge의 보이는 창에서 콘텐츠 1440×900 px, 밝은 테마, 도면 125%로 찍었다. 탐색기·부품 목록·속성을 접었다. 비교 표의 부분 캡처는 같은 배율이다. 십자 표시는 포인터 위치다.
- **실제 결과**는 플러그인이 현재 회로 사본과 리비전으로 상주 코어의 `apply`를 호출해 받았다. 성공하면 반환한 `layout`을 기존 도면에 표시했다. 거절되면 원래 도면을 유지했다. 목표가 아직 없는 점선은 포인터 안내다.
- **시안으로 연출한 부분**은 꺾임 초안, 손잡이와 맞춤선, 강조 범위, 거절 표시, 상태 줄 문구다. 새 제스처는 장면별 입력값으로 대신했다. 확정 장면은 같은 연산을 기존 편집 이력에 적용했다. 자동 복귀는 시안용 우클릭 항목을 직접 눌렀다. 시안 코드는 제품에 포함하지 않는다.

## 1. 벅에서 꺾임 넣기

`examples/buck.litzsim` 사본에서 `Q1.g`와 `PWM.out`을 분리했다. 두 단자만 찍으면 [자동으로 잇는다](../reviews/assets/660-route-edit-mockups/03-auto.png). 꺾임이 없으면 `viaGrid`를 생략한다. 빈 격자를 클릭할 때마다 초안에 한 점을 넣는다. 아래는 (7, 4)를 찍고 (7, 3)을 가리킨 상태다.

![PWM 출력에서 첫 꺾임을 지나 Q1 게이트 쪽으로 움직이는 초안](../reviews/assets/660-route-edit-mockups/01a-bend.png)

| 가 · 다음 동작까지 안내 **추천** | 나 · 개수와 취소 위주 |
| --- | --- |
| ![긴 안내](../reviews/assets/660-route-edit-mockups/01a-bend-detail.png) | ![짧은 안내](../reviews/assets/660-route-edit-mockups/01b-bend-detail.png) |
| [전체 창](../reviews/assets/660-route-edit-mockups/01a-bend.png) · 빈 곳을 누르면 취소되던 동작이 바뀐다는 점을 알기 쉽다. 좁은 창에서는 길다. | [전체 창](../reviews/assets/660-route-edit-mockups/01b-bend.png) · 짧게 읽히지만 어디를 누르면 끝나는지 알기 어렵다. |

- (7, 3)도 찍고 [Q1.g를 가리키면](../reviews/assets/660-route-edit-mockups/04-pin.png) `connect`에 `viaGrid: [[7,4],[7,3]]`을 보낸 결과를 보여 준다. 마지막 단자를 클릭하면 [두 꺾임을 한 번에 확정한다](../reviews/assets/660-route-edit-mockups/05-fixed.png). 도선에서 끝내는 예는 3절에 있다.
- [Esc를 누른 모습](../reviews/assets/660-route-edit-mockups/02-cancel.png)처럼 전체 초안을 버린다. 기존처럼 끌어 빈 곳에 놓아도 취소한다. 클릭과 끌기를 구분한다.

## 2. PFC 비교기 앞의 T점 옮기기

`examples/pfc.litzsim` 사본에서 `Duty1`의 고정만 풀어 보니 비교기 앞에 교차가 없었다. 교차를 보여 주기 위해 원본의 T점을 `moveJunction`으로 (34, 33)에서 (38, 32)로 옮겨 시작했다. 같은 위치에서 먼저 표시 시점을 비교하고, 도선을 선택한 뒤 크기를 비교한다.

| 가 · 선택할 때 표시 **추천** | 나 · 포인터를 올리면 표시 |
| --- | --- |
| ![포인터를 올려도 손잡이가 없는 도선](../reviews/assets/660-route-edit-mockups/06a-hover-detail.png) | ![포인터를 올린 네트에 손잡이 표시](../reviews/assets/660-route-edit-mockups/06b-hover-detail.png) |
| [전체 창](../reviews/assets/660-route-edit-mockups/06a-hover.png) · 지나갈 때 반원과 접속점이 잘 보인다. 첫 이동 전에 선택이 필요하다. | [전체 창](../reviews/assets/660-route-edit-mockups/06b-hover.png) · 바로 잡을 수 있다. 새 가지를 시작하려던 자리에 손잡이가 나타날 수 있다. |

| 가 · 사각형 8 px, 원 지름 14 px **추천** | 나 · 사각형 12 px, 원 지름 18 px |
| --- | --- |
| ![작은 손잡이와 교차 반원](../reviews/assets/660-route-edit-mockups/07a-small-detail.png) | ![큰 손잡이와 교차 반원](../reviews/assets/660-route-edit-mockups/07b-large-detail.png) |
| [전체 창](../reviews/assets/660-route-edit-mockups/07a-small.png) · 짧은 선에서도 선 자체가 많이 남는다. 작은 사각형을 정확히 겨냥해야 한다. | [전체 창](../reviews/assets/660-route-edit-mockups/07b-large.png) · 잡을 곳이 눈에 띈다. 단자 옆 한 칸짜리 선분을 더 많이 덮는다. |

크기는 화면 기준이며 테두리 두께를 뺀 도형 치수다. 진한 띠는 선택한 선분, 옅은 띠는 같은 네트다. 원 안에는 실제 접속점을 남기고 사각형은 비운다. 삭제는 기존처럼 선택한 가지에만 적용한다.

![Duty1 출력을 지나는 행과 비교기 왼쪽 열에 맞춘 T점](../reviews/assets/660-route-edit-mockups/08-junction.png)

- 원을 (34, 33)으로 끌면 점선이 `Duty1.out`의 행과 위아래로 이어질 열을 보여 준다. `moveJunction` 결과에서 `car1`의 반원이 사라지고 회로 전체 교차는 4개에서 3개로 줄었다. [확정 뒤](../reviews/assets/660-route-edit-mockups/09-junction.png)에도 같다. 이전 T점 자리에는 코어가 옮긴 `Car1` 이름이 와서 잔상을 남기지 않았다.
- [세로선 손잡이를 오른쪽 한 칸 옮긴 모습](../reviews/assets/660-route-edit-mockups/10-segment.png)은 같은 시작 도면의 별도 예다. `Duty1.out` 옆 (26, 32)–(26, 33)을 골라 `dragSegment`에 현재 선분과 `deltaGrid: 1`을 보냈다. 세로선은 좌우로, 가로선은 위아래로 움직인다.

## 3. 손잡이 사이에서 새 가지 끌기

벅 사본의 `VC.p`만 분리했다. [선택한 output 도선](../reviews/assets/660-route-edit-mockups/12-branch.png)의 중앙 사각형 오른쪽 (20, 2)에서 시작한다. 클릭은 선택, 손잡이 밖에서 4 화면 px 이상 끌면 [새 가지](../reviews/assets/660-route-edit-mockups/13-pull.png)다. 실제 기존 동작에서 3 px까지 선택이 남고 4 px에서 풀렸다. 끝점이 시작 격자에 머무는 동안 점선은 보이지 않았다.

| 시작 → 끝 | 놓거나 클릭하기 전 | 한 번에 확정한 뒤 |
| --- | --- | --- |
| 도선 → 단자 | [VC.p 고리와 예상 경로](../reviews/assets/660-route-edit-mockups/14-aim.png) | [output에서 위로 갈라진 가지](../reviews/assets/660-route-edit-mockups/15-new.png) |
| 단자 → 도선 | [VC.p에서 (25, 0), (20, 0)을 찍고 도선 위로](../reviews/assets/660-route-edit-mockups/16-attach.png) | [두 꺾임과 분기점](../reviews/assets/660-route-edit-mockups/17-wire.png) |

두 행은 각각 원래 사본에서 시작했다. 같은 선분의 (20, 2)를 첫 행은 `connect.attachA`, 둘째 행은 `attachB`로 지정했다. 둘째 행은 `viaGrid`도 함께 보냈다. 두 입력 모두 코어가 반환한 분기점을 쓴다. 일반 자동 연결에서 경로를 지정하지 않을 때는 기존 `connect`를 유지한다.

- [단자가 먼저 잡히는 경우](../reviews/assets/660-route-edit-mockups/12-pin-first.png)에는 `VC.p`에서 출발해 `R1.p`보다 장면 10단위 위의 선을 가리켰다. 반 격자(16단위) 안의 단자에 고리가 생긴다.
- [반원 꼭대기의 모호한 대상](../reviews/assets/660-route-edit-mockups/11-crossing.png)은 두 네트를 경고색으로 표시하고 연결하지 않는다. PFC의 반원 아래 중심은 세로선 `Duty1`, 왼쪽 호는 `car1`으로 판정됐다. [기존 판정](../design-rules.md#배선-그리기)을 유지한다. 고정할 지점이 점프 위이거나 같은 네트의 두 가지가 똑같이 가까우면 임의로 선분을 고르지 않고 직선 한 곳을 다시 가리키도록 안내한다.

## 4. C1을 옮길 때 막히는 곳과 자동 복귀

벅 사본에서 `ground`의 (21, 6)–(25, 6)을 `dragSegment`로 두 칸 내렸다. 오른쪽 전압계 아래에 생긴 우회가 복귀 범위를 보여 준다. 각 이동은 C1 중심 (18, 4)에서 시작한다.

| 위로 한 칸 이동 가능 | L1 자리에서 연결 불가 |
| --- | --- |
| ![접지선이 연장된 C1](../reviews/assets/660-route-edit-mockups/18-extend.png) | ![L1 위치에서 막힌 C1의 아래 단자](../reviews/assets/660-route-edit-mockups/19a-pin.png) |
| (18, 3)으로 옮기면 `C1.n`에서 레일까지 한 칸이 두 칸으로 늘어난다. | (15, 1)로 옮기면 `C1.n`이 L1 몸체 위 (15, 2)에 온다. 코어가 이 단자에서 `ground`로 갈 길을 찾지 못했다. |

거절 시 원래 회로를 유지하고 후보 위치를 점선으로 표시한다. 아래 두 안 모두 ×와 상태 줄로 거절을 알린다. 놓아도 이동을 적용하지 않는다.

| 가 · 막힌 위치만 표시 **추천** | 나 · 관련 네트도 함께 표시 |
| --- | --- |
| ![단자와 후보 테두리만 강조](../reviews/assets/660-route-edit-mockups/19a-pin.png) | ![ground 네트 전체에 경고 띠 표시](../reviews/assets/660-route-edit-mockups/19b-net.png) |
| 어느 단자를 옮겨야 하는지 바로 보인다. 레일 이름은 상태 줄에서 읽어야 한다. | 어느 레일에 이어야 하는지 보인다. 멀리 있는 정상 가지까지 잘못된 듯 보일 수 있다. |

[C1 자체가 레일을 덮는 경우](../reviews/assets/660-route-edit-mockups/20-rail.png)에는 (18, 6)에서 `routeConflict`가 났다. 이때는 충돌 구간 중앙에 ×를 놓는다. 두 실패 모두 회로를 바꾸지 않았다.

![레일 한 부분을 우클릭했을 때 밝힌 ground 전체와 자동 복귀 메뉴](../reviews/assets/660-route-edit-mockups/21-menu.png)

**구현 결정 변경** · SDK 0.55.0의 `ContextMenu`에는 항목을 가리키거나 메뉴를 닫을 때의 콜백이 없어, 도선 우클릭으로 메뉴를 열 때부터 네트 전체를 강조하고 항목 실행·Esc·다음 포인터 누름·선택 변경 때 해제한다.

시안에서는 **이 네트 자동 배선으로 되돌리기**를 가리킬 때 전체를 강조한다. 선택한 한 가지를 지우는 **도선 삭제**와 구분하기 위해서다. `clearNetRoute`는 `ground`의 단자 6개를 유지하며 경로 고정만 푼다. `input`의 고정은 남는다. 전압원 단락 확인은 기존 절차를 유지한다.

| [자동 복귀 직후](../reviews/assets/660-route-edit-mockups/22-auto.png) | [Ctrl+Z 한 번](../reviews/assets/660-route-edit-mockups/23-undo.png) |
| --- | --- |
| ![전압계 아래 우회가 사라진 자동 배선](../reviews/assets/660-route-edit-mockups/22-auto.png) | ![전압계 아래 우회와 원래 고정 복원](../reviews/assets/660-route-edit-mockups/23-undo.png) |

## 확인한 범위와 구현 전 참고점

- 두 꺾임의 단자 연결, T점 이동, 양방향 가지 연결 두 건, 자동 복귀에서 미리보기와 적용 뒤의 리비전 및 도선 경로를 대조했다. 자동 복귀 후 `Ctrl+Z` 한 번으로 시작 리비전과 전체 도선 경로가 복원됐다. 캡처에서 게이트·비교기 단자, 전압계 극성, 반원과 분기점, 기호와 라벨을 확인했다.
- 두 이동 거절 응답에서 `reason`과 `targetId`는 별도 필드였고 좌표는 `message`에만 있었다. 시안은 메시지의 장면 좌표 `[480,64]`와 `[561,192]..[591,192]`를 읽어 표시했다. 구현 전에 코어가 진단 위치를 구조화해 줄지 검토해야 한다. 충돌 위치 계산은 코어가 맡는다.
- 새 손잡이의 실제 포인터 판정, 연속 꺾임 입력과 초안 취소 처리, 단락 확인 창, 재열기·CLI 대조, PFC 입력 지연과 오조작률은 시험하지 않았다. 좁은 창과 어두운 테마도 확인하지 않았다.

## 소유자 결정 기록(2026-12-13)

1. **가** · 꺾임을 넣을 때 추가·연결·취소를 모두 안내한다.
2. **가** · 도선을 선택한 뒤에 손잡이를 표시한다.
3. **가** · 사각형 한 변은 8 px, 원 지름은 14 px로 한다.
4. **가** · 이동이 막히면 거절 위치만 표시한다.
