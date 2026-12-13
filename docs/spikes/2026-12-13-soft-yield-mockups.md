# 고친 선을 자동 배선으로 돌릴 때의 화면 시안

2026-12-13 · [이슈 #668](https://github.com/litzio/litzsim/issues/668) 1단계 · [화면 규칙](../ui-rules.md) · **소유자 결정(2026-12-13) · 1가·2가 채택**

**채택된 동작** · 소자·구조 편집 때 고친 선을 최대한 유지한다. 끝 선분을 먼저 조절하고, 안 되면 그 가지만 다시 찾는다. 그래도 고정선을 유지할 수 없으면 그 네트만 자동 배선으로 돌리고 상태 줄에 알린다. `Ctrl+Z` 한 번으로 편집과 선 모양을 함께 되돌린다.

소자를 끄는 동안 고정이 풀릴 네트에만 경고색 점선 띠를 깐다. 놓은 뒤에는 다음 조작까지 상태 줄 왼쪽의 조작 안내를 “ground, input 배선 2개를 자동으로 바꿈 · Ctrl+Z로 되돌리기”처럼 네트 이름·개수와 되돌리는 방법으로 교체한다. 오른쪽 속성은 그대로 둔다.

## 1. 끌 때 어느 선이 풀리는지 어떻게 보일까?

[벅 예제](../../examples/buck.litzsim)에서 C1을 (18, 4)에서 (18, 6)으로 내린다. 아래는 이동 전이다. C1 바로 아래의 가로선이 사람이 고정한 `ground`다.

![C1을 선택한 벅 회로와 C1 아래를 지나는 고정 귀환선](../reviews/assets/668-soft-yield-mockups/00-start.png)

두 안 모두 놓으면 생길 **같은 자동 경로**를 보여 준다. C1이 원래 레일 자리에 오면서 레일이 두 칸 내려가고 D1 아래 분기도 바뀐다. 아래에는 “놓으면 ground 배선을 자동으로 바꿈 · Esc 취소”를 표시한다.

| 가 · 풀릴 네트에만 경고색 점선 띠 **채택** | 나 · 평소처럼 실선만 표시 |
| --- | --- |
| ![검은 선과 분기점 뒤로 경고색 점선 띠가 이어진 모습](../reviews/assets/668-soft-yield-mockups/01a-band-detail.png) | ![같은 위치에서 띠 없이 보이는 귀환선](../reviews/assets/668-soft-yield-mockups/01b-plain-detail.png) |
| [도면과 상태 줄](../reviews/assets/668-soft-yield-mockups/01a-band.png) · C1에서 멀리 떨어진 가지까지 고정이 풀린다는 점이 보인다. 여러 선이 몰리면 띠가 복잡해진다. | [도면과 상태 줄](../reviews/assets/668-soft-yield-mockups/01b-plain.png) · 확정 뒤 모습과 같다. 상태 줄을 놓치면 끝 선분만 늘어난 경우와 구별하기 어렵다. |

가안은 실선과 접속점을 그대로 두고 뒤에만 띠를 그린다. 이동이 가능하므로 ×는 없다. 고정을 유지할 수 있는 위치로 돌아가거나 `Esc`로 취소하면 띠와 안내를 지운다. 선 자체를 고치다 거절될 때는 [기존 4가](2026-12-13-route-edit-mockups.md#4-c1을-옮길-때-막히는-곳과-자동-복귀)대로 막힌 위치에만 ×를 표시한다.

## 2. 놓은 뒤 상태 줄에 무엇을 남길까?

아래는 PWM을 (4, 0)에 둔 사본에서 C1과 PWM을 함께 두 칸 내린 예다. `input`은 PWM 위로 돌아가고 `ground`는 C1 밑으로 내려간다. 놓은 뒤에는 띠를 지운다.

![두 네트의 고정이 풀린 뒤 왼쪽 안내 자리에 이름 두 개와 개수, Ctrl+Z를 표시한 벅 회로](../reviews/assets/668-soft-yield-mockups/03a-hint.png)

| 가 · 다음 조작까지 왼쪽 조작 안내를 교체 **채택** | 나 · 선택 안내를 두고 오른쪽에 요약 |
| --- | --- |
| [![ground 배선을 자동으로 바꿈 · Ctrl+Z로 되돌리기](../reviews/assets/668-soft-yield-mockups/02a-hint-detail.png)](../reviews/assets/668-soft-yield-mockups/02a-hint.png) | [![자동 배선 전환 · ground · Ctrl+Z](../reviews/assets/668-soft-yield-mockups/02b-end-detail.png)](../reviews/assets/668-soft-yield-mockups/02b-end.png) |
| [![ground, input 배선 2개를 자동으로 바꿈 · Ctrl+Z로 되돌리기](../reviews/assets/668-soft-yield-mockups/03a-hint-detail.png)](../reviews/assets/668-soft-yield-mockups/03a-hint.png) | [![자동 배선 전환 · ground, input (2개) · Ctrl+Z](../reviews/assets/668-soft-yield-mockups/03b-end-detail.png)](../reviews/assets/668-soft-yield-mockups/03b-end.png) |
| 미리보기와 같은 자리에서 결과를 읽는다. 다음 조작까지 회전·반전 안내가 가려진다. | 선택 단축키를 계속 볼 수 있다. 창이 좁으면 경고 요약과 실행 시간 자리까지 필요하다. |

표의 캡처를 누르면 도면도 볼 수 있다. 가안은 다음 조작이나 선택 변경, 실행 취소 때 기존 안내로 돌아간다. 셋 이상이면 “ground 등 3개 네트의 배선을 자동으로 바꿈 · Ctrl+Z로 되돌리기”처럼 첫 이름과 총수를 남긴다. 같은 이름도 범위가 다르면 따로 센다. 창이 좁으면 긴 이름부터 줄인다.

## Rust 코어에서 바꿀 범위

[공통 편집 연산](../../crates/litzsim-core/src/circuit/edit.rs)에서 처리한다. 미리보기는 사본에 같은 `apply`를 보내고, 확정은 한 배치로 기록한다. [v21](../guide/file-format.md#고정-배선-경로)에서 해당 범위의 `routes` 항목만 빼면 된다. 자동 양보 자체는 `nets`나 라벨 분할 규칙, 측정 방향을 바꾸지 않는다.

| 진입점 | 바꿀 부분과 남길 검사 |
| --- | --- |
| `move`(연속 이동 포함), `rotate`, `mirror`, `rotateGroup`, `mirrorGroup` | 전체가 함께 움직이면 트리도 함께 변환한다. 일부만 움직이면 [끝 선분 조절 → 가지 재탐색](../../crates/litzsim-core/src/layout/routing/repair.rs)을 유지한다. [`relocate`와 `check_edit`](../../crates/litzsim-core/src/circuit/edit/routes.rs)에서 복구 실패나 새 충돌을 일으킨 고정 네트만 푼다. 움직인 기호가 다른 고정선을 덮는 경우도 포함한다. |
| `insertInBranch` | **유지 결정(2026-12-13)** · `place_insert`는 중점 양옆의 대체 자리까지 찾아 고정선을 먼저 지킨다. 이 탐색이 있어야 PFC와 인터리브드 벅에서 이미 성공하던 삽입 위치와 고정선이 보존된다. 후보를 모두 소진하면 중점에서 자동 배선으로 전환한다. 선택 선분 확인, 기호 겹침 검사, 양쪽 네트 분할과 계기 p→n 방향은 유지한다. |
| `createSubcircuit`, `expandSubcircuit` | [`route_fold`](../../crates/litzsim-core/src/circuit/edit/subcircuit.rs)는 접은 블록 안팎을 모두 검사한다. 접거나 펼칠 때 `rebuild`가 경계의 고정 가지를 다시 잇지 못하면 해당 네트를 자동으로 돌린다. 필수 경유점과 기존 성공 배치를 지키기 위해 포트 바깥 이동·이웃 순서 교환을 모두 시도한 뒤에만 고정선을 푼다. |
| 포트 편집 | `edits_ports`로 포트 변경을 추적한다. 정의 안과 `check_instances`가 검사하는 최상위·중첩 사용처별로 판단한다. 연결된 포트 삭제 금지와 이름 대응을 유지한다. 같은 함수를 쓰는 정의 가져오기까지 일괄 적용하지 않는다. |

- **엄격한 거절 유지** · `moveJunction`, `dragSegment`, `setNetRoute`, 위치를 명시한 `connect`(`viaGrid`·`attachA`·`attachB`)는 요청한 경로를 만들 수 없으면 배치 전체를 취소한다. 직접 지정한 `clearNetRoute`도 기존대로 둔다.
- **접기에서 남는 문제** · [#656](https://github.com/litzio/litzsim/issues/656)은 고정선이 없어도 라벨 그룹의 해석 연결이 끊기는 문제다. `check_fixed_cuts`의 `subcircuitLabelSplit` 거절은 유지한다. [#657](https://github.com/litzio/litzsim/issues/657)의 성공한 접기·펼치기 뒤 모양 복원과 [#659](https://github.com/litzio/litzsim/issues/659)의 블록 겹침·빈자리 탐색도 별개다.
- **AI·CLI 응답** · 첫 장면의 `receipt.routeChanges` 항목은 `{"scope":null,"netId":"ground","before":"fixed","after":"auto","reroutedPins":[],"yielded":true}`다. `layout.fixedNetIds`에는 `input`만 남고 `receipt.nets`는 비어 있다. 정의 안에서는 `scope`에 정의 이름이 온다. 재탐색으로 고정을 지킨 경우와 수동 해제는 자동 양보 알림에서 뺀다.
- **구현 때 확인** · `routeFailed`의 대상은 막힌 자동 네트일 수도 있다. 원인이 된 고정선을 식별하고 자동 배선 뒤에도 새로 끊긴 연결·고립 단자를 검사한다. 분할·병합·범위 이동으로 ID가 바뀌면 `fixed → absent`가 되거나 새 자동 네트가 변경 목록에 없을 수 있다. 수동 해제도 `fixed → auto`이므로 혼합 배치에서 양보한 네트를 구별할 방법을 확인한다.

## 캡처와 검증 범위

- Windows x64 GNU 개발 빌드 `5157665`에서 벅 사본에 C1 이동만 적용하면 `ground`와 `routeConflict`가 났다. 두 번째 사본에서는 PWM을 먼저 (4, 0)에 두고 C1과 PWM을 각각 (18, 6), (4, 2)로 옮겼다. 한 네트만 풀면 다른 쪽이 충돌했다.
- 시안은 **현재 CLI로 필요한 네트에 `clearNetRoute`를 명시한 뒤 이동을 같은 배치로 적용**해 만들었다. 두 예 모두 `layout.issues`가 비었고 재열기 뒤 선분이 같았다. CLI `undo` 한 번으로 시작 리비전·선분·고정 목록이 돌아왔다.
- Windows Edge 헤드리스에서 [플러그인 도면 렌더러](../../plugin/schematic.jsx)에 위 결과를 넣고 [편집기](../../plugin/editor.jsx)의 도면 틀과 상태 줄 스타일을 사용했다. 밝은 테마의 색·글꼴을 시안용으로 지정했다. 도면 125%, 캡처 1218×478 px, 부분 캡처도 같은 배율이다. Q1 단자, VC 극성, 분기점과 라벨을 확인했다.
- 점선 띠와 안내 문구는 시안이다. 자동 양보 판정, 실제 Host에서 끌기·취소·`Ctrl+Z`, 좁은 창과 어두운 테마는 검증하지 않았다.
