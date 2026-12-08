# 소자 속성 편집 시작 자리 시안

2026-12-09 · [이슈 #477](https://github.com/litzio/litzsim/issues/477) · 화면 시안 · 소유자 결정 대기.

## 문제

소유자 보고(2026-12-09): 대부분의 설정을 오른쪽 속성 패널에서 하므로 소자를 누른 뒤 포인터를 패널까지 옮겨 다시 눌러야 한다. 이 문서의 기준 화면(1440×900, 부품 보기와 속성 패널 열림, 56%)에서 저항 `R1` 기호 중심과 **저항** 값 칸 중심 사이는 821 px였다. 지금은 소자를 선택해도 입력 초점이 도면에 남는다. 패널이 열려 있으면 일반 소자 더블클릭은 아무 일도 하지 않는다. 칸을 누르면 커서가 값 끝에 놓여 기존 값이 선택되지 않는다.

![지금 화면: 저항 R1을 선택한 모습. 기호와 값 칸 사이가 멀다](../reviews/assets/477-properties-edit-mockups/00-now-resistor-selected.png)

이 문서는 세 안을 같은 빌드에서 동작시켜 찍은 캡처와 관찰만 담는다. 한 안을 고르지 않는다.

## 시험 조건

- 화면: Litzio `origin/master`(`86d79131e`)의 별도 worktree에서 production HTTP Host를 격리된 데이터 폴더로 실행하고, `cargo xtask plugin` 산출물을 설치했다. Windows Edge(headed, 고정 프로필), 보기 1440×900, 배율 1, 밝은 테마. 탐색기는 접었다.
- 회로: `examples/buck-dual-loop.litzsim` 사본에 저항 `R1`(입력)·`R2`(다이오드 쪽)·`R3`(출력 오른쪽 끝)을 코어 `apply`로 더했다. 사본은 커밋하지 않았다.
- 대상: 저항(값 1개), PI 제어기 `PI_V`(값 5개와 갱신 시점), 샘플러 `ZOH_V`(샘플링 시점 선택 상자).
- 조작: Playwright CLI로 실제 화면에 포인터 이동·누름과 키를 보냈다. 사람이 손으로 조작한 기록은 아니다.

## 세 안의 동작

시안 코드는 위 도구 줄의 임시 선택 상자(**현재**, **현재 · 값 칸 위로**, **가**, **나**, **다**)로 바꾼다. 세 안 모두 라벨과 전달함수가 아닌 소자를 더블클릭하거나, 소자 하나를 선택한 채 도면에서 `Enter`를 누르면 시작한다. 라벨 팝오버와 전달함수 대화상자는 그대로다. 값 칸은 오른쪽 패널의 칸 부품을 그대로 쓰고 같은 코어 편집 연산(`setParameter` 등)을 호출한다.

| 안 | 여는 자리 | 첫 초점 | 적용 | 취소 | 나머지 속성 |
| --- | --- | --- | --- | --- | --- |
| 가. 초점 이동 | 오른쪽 패널. 숨겨져 있으면 연다 | 첫 값 칸, 기존 값 전체 선택 | `Enter`. 적용 뒤 초점은 도면 | `Esc`는 지금처럼 그 칸의 초안만 버린다 | 패널 그대로 |
| 나. 소자 옆 팝오버 | 소자 오른쪽 `ui.Popover`(공간이 없으면 왼쪽). 값 칸만 | 같음 | `Enter` 또는 **적용**: 적용하고 닫는다 | `Esc`·**취소**·바깥 클릭: 연 뒤 적용된 편집을 되돌리고 닫는다 | 이름·기록·배치·단자는 오른쪽 패널 |
| 다. 대화상자 | `ui.Dialog`. 오른쪽 패널과 같은 항목(이름, 값, 기록, 배치, 단자) | 같음 | `Enter` 또는 **적용**: 적용하고 닫는다 | `Esc`·**취소**·닫기 단추: 나와 같다 | 오른쪽 패널도 그대로 있다 |

- 나·다에서 `Tab`으로 다음 칸에 가면 앞 칸은 지금 패널처럼 바로 적용된다. 시안의 취소는 연 뒤 늘어난 편집 기록을 되돌리기로 거둔다. 그래서 취소한 편집이 **다시 실행** 목록에 남는다.
- 선택 상자(샘플링 시점 등)는 고르는 즉시 적용된다. 지금 패널과 같다.

### 기존 동작과의 충돌

- 일반 소자 더블클릭은 지금 숨긴 속성 패널을 다시 연다([화면 규칙](../ui-rules.md)의 **속성 숨김과 복원**). 가는 이 동작에 첫 값 칸 초점을 더한다. 나·다에서는 더블클릭이 팝오버나 대화상자를 열고 숨긴 패널은 그대로 둔다.
- 도면의 `Enter`는 소자를 옮긴 뒤 연결 추천이 보일 때 추천을 받아들인다. 시안은 추천을 먼저 처리한다. 추천이 떠 있는 동안 `Enter`는 편집을 열지 않는다.
- 초점이 간 라벨의 `Enter`·`Space`(라벨 팝오버)와 빈 곳 더블클릭(빠른 삽입)은 바뀌지 않는다.

## 캡처

[캡처 폴더](../reviews/assets/477-properties-edit-mockups/). 파일 이름의 `a`·`b`·`c`는 가·나·다다.

| 장면 | 가. 초점 이동 | 나. 소자 옆 팝오버 | 다. 대화상자 |
| --- | --- | --- | --- |
| 저항 열린 직후 | [a-01](../reviews/assets/477-properties-edit-mockups/a-01-resistor-opened.png) | [b-01](../reviews/assets/477-properties-edit-mockups/b-01-resistor-opened.png) | [c-01](../reviews/assets/477-properties-edit-mockups/c-01-resistor-opened.png) |
| 저항 1k → 2.2k 적용 뒤 | [a-02](../reviews/assets/477-properties-edit-mockups/a-02-resistor-applied.png) | [b-02](../reviews/assets/477-properties-edit-mockups/b-02-resistor-applied.png) | [c-02](../reviews/assets/477-properties-edit-mockups/c-02-resistor-applied.png) |
| PI 열린 직후 | [a-03](../reviews/assets/477-properties-edit-mockups/a-03-pi-opened.png) | [b-03](../reviews/assets/477-properties-edit-mockups/b-03-pi-opened.png) | [c-03](../reviews/assets/477-properties-edit-mockups/c-03-pi-opened.png) |
| PI kp 3, ki 10k 적용 뒤 | [a-04](../reviews/assets/477-properties-edit-mockups/a-04-pi-applied.png) | [b-04](../reviews/assets/477-properties-edit-mockups/b-04-pi-applied.png) | [c-04](../reviews/assets/477-properties-edit-mockups/c-04-pi-applied.png) |
| 샘플러 열린 직후 | [a-05](../reviews/assets/477-properties-edit-mockups/a-05-sampler-opened.png) | [b-05](../reviews/assets/477-properties-edit-mockups/b-05-sampler-opened.png) | [c-05](../reviews/assets/477-properties-edit-mockups/c-05-sampler-opened.png) |
| 샘플링 시점 목록 펼침 | [a-06](../reviews/assets/477-properties-edit-mockups/a-06-sampler-select-open.png) | [b-06](../reviews/assets/477-properties-edit-mockups/b-06-sampler-select-open.png) | [c-06](../reviews/assets/477-properties-edit-mockups/c-06-sampler-select-open.png) |
| 고정 주파수 50k 입력 중 | — | [b-07](../reviews/assets/477-properties-edit-mockups/b-07-sampler-fixed-typing.png) | [c-07](../reviews/assets/477-properties-edit-mockups/c-07-sampler-fixed-typing.png) |
| 샘플러 적용 뒤 | [a-07](../reviews/assets/477-properties-edit-mockups/a-07-sampler-applied.png) | [b-08](../reviews/assets/477-properties-edit-mockups/b-08-sampler-applied.png) | [c-08](../reviews/assets/477-properties-edit-mockups/c-08-sampler-applied.png) |

나의 가장자리 장면:

| 장면 | 캡처 |
| --- | --- |
| 속성 패널 옆의 `R3`: 팝오버가 오른쪽 패널의 같은 칸을 덮는다 | [b-09](../reviews/assets/477-properties-edit-mockups/b-09-edge-r3-over-panel.png) |
| 패널을 숨기고 창 오른쪽 끝(x 1315)에 놓인 `R3`: 왼쪽으로 뒤집혀 `VS`·`VR1`·`LOAD`를 덮는다 | [b-10](../reviews/assets/477-properties-edit-mockups/b-10-edge-r3-window-right.png) |
| 75%로 확대해 도면 오른쪽 아래에 놓인 `PI_I`: 팝오버 아래 끝이 창 900 px 중 895 px까지 내려와 확대 도구와 상태 줄을 덮는다 | [b-11](../reviews/assets/477-properties-edit-mockups/b-11-edge-pi-lower-right.png) |

| 가. PI 열린 직후 | 나. PI 열린 직후 | 다. PI 열린 직후 |
| --- | --- | --- |
| ![가 PI](../reviews/assets/477-properties-edit-mockups/a-03-pi-opened.png) | ![나 PI](../reviews/assets/477-properties-edit-mockups/b-03-pi-opened.png) | ![다 PI](../reviews/assets/477-properties-edit-mockups/c-03-pi-opened.png) |

## 조작 수 비교

같은 회로에서 두 작업을 네 화면으로 각각 실행했다. 포인터는 첫 대상 소자 위에서 시작했다. 이동 거리는 기록한 포인터 위치 사이의 직선 거리 합이다(CSS px). 더블클릭은 클릭 2번으로 센다. 값 글자는 모든 화면에서 같아 따로 적었다.

| 작업 | 화면 | 클릭 | 키(값 글자 제외) | 값 글자 | 도면↔패널 넘나듦 | 포인터 이동 |
| --- | --- | --- | --- | --- | --- | --- |
| 저항 3개(`R1` 2.2k, `R2` 3.3k, `R3` 4.7k) | 지금 | 6 | 6 (`Ctrl+A` 3, `Enter` 3) | 12 | 5 | 2,604 px |
| | 가 | 6 (더블클릭 3) | 3 (`Enter` 3) | 12 | 0 | 606 px |
| | 나 | 6 (더블클릭 3) | 3 | 12 | 0 | 606 px |
| | 다 | 6 (더블클릭 3) | 3 | 12 | 0 | 606 px |
| PI `kp` 3, `ki` 10k | 지금 | 2 | 3 (`Ctrl+A`, `Tab`, `Enter`) | 4 | 1 | 655 px |
| | 가 | 2 (더블클릭 1) | 2 (`Tab`, `Enter`) | 4 | 0 | 0 px |
| | 나 | 2 (더블클릭 1) | 2 | 4 | 0 | 0 px |
| | 다 | 2 (더블클릭 1) | 2 | 4 | 0 | 0 px |

- 지금 화면에서 값 칸을 누르면 커서가 값 끝에 놓인다. 기존 값을 지우려고 `Ctrl+A`를 썼다.
- 모든 실행 뒤 패널의 값과 도면 표기가 입력한 값으로 바뀐 것을 확인했다.

소자 중심에서 첫 초점 칸 중심까지의 거리(시선이 옮겨 가는 거리)는 다음과 같았다. 가는 포인터가 움직이지 않아도 이 거리만큼 눈이 패널로 간다.

| 소자 | 가 | 나 | 다 |
| --- | --- | --- | --- |
| `R1` | 821 px | 146 px | 253 px |
| `PI_V` | 655 px | 231 px | 223 px |
| `ZOH_V` | 620 px | 180 px | 290 px |

## 화면에서 확인한 사실

### 가. 초점 이동

- 패널 칸을 그대로 쓰므로 칸의 모양·계산 결과 표시·오류 위치가 지금과 같다. PI의 다섯 칸과 갱신 시점이 900 px 높이 패널에 스크롤 없이 보였다.
- 숨긴 패널에서 시작하면 패널을 열고 첫 값 칸에 초점을 준다. 도면의 `R1`은 가로로 5 px 움직였다.
- 적용 뒤 초점: **도면으로 돌아가게** 정했다. 지금처럼 칸에 남겨 두고 해 보면 `Enter` 직후 누른 `Ctrl+Z`가 회로가 아니라 칸의 글자 되돌리기로 가서 칸에 `2`가 남았고(회로는 2.2k), 이어서 누른 `R`이 칸에 `2r`로 입력됐다. 도면으로 돌아가면 `Ctrl+Z`·`Delete`·부품 단축키가 바로 도면에 적용되고, 같은 소자를 다시 고치려면 `Enter`로 같은 칸에 돌아온다. PI처럼 칸이 여러 개면 `Tab`으로 옮기고 마지막에 `Enter`를 누른다.

### 나. 소자 옆 팝오버

- 저항 팝오버(320×197 px)는 `R1` 바로 오른쪽에 놓여 `Q1`·`D1`·`R2`·`L1` 쪽 도면을 덮었다([b-01](../reviews/assets/477-properties-edit-mockups/b-01-resistor-opened.png)).
- PI 팝오버의 내용은 240×518 px로 도면 오른쪽 절반(`I_REF`·`ERR_I`·`PI_I`·확대 도구)을 덮었다([b-03](../reviews/assets/477-properties-edit-mockups/b-03-pi-opened.png)).
- 샘플러에서 선택 상자를 펼쳐도 팝오버는 열린 채였고, 목록에서 고른 뒤에도 남았다. 선택 상자는 브라우저 기본 목록이라 초점이 팝오버 밖으로 나가지 않는다. 고정 주파수로 바꾸면 칸 구성이 바뀌며 팝오버 높이가 줄었다.
- 목록이 펼쳐진 채 `Esc`를 보내자 목록과 팝오버가 함께 닫히고 연 뒤의 편집이 취소됐다. 자동화가 보낸 키에서 관찰했으며 실제 키보드에서도 같은지는 확인하지 않았다.
- 바깥 도면을 누르면 입력 중인 값을 적용하지 않고 닫혔다.
- 칸을 포인터로 누르면 지금 패널처럼 커서가 값 끝에 놓였다.

### 다. 대화상자

- SDK 대화상자는 창 가운데에 놓이고 뒤 화면 전체를 흐리게 한다. 대상 소자와 도면은 흐려져 읽을 수 없었다([c-01](../reviews/assets/477-properties-edit-mockups/c-01-resistor-opened.png)).
- 저항 대화상자는 384×596 px였다. PI와 샘플러는 높이 제한(보기 높이의 60%) 때문에 대화상자 안에 스크롤이 생겼고 배치·단자 연결은 스크롤해야 보였다([c-03](../reviews/assets/477-properties-edit-mockups/c-03-pi-opened.png)).
- 이름 칸이 첫 줄이고 초점은 그 아래 첫 값 칸에 간다. 패널과 같은 항목이라 삭제·연결 끊기도 대화상자 안에서 바로 실행된다.

### 공통 개선 후보: 값 칸을 이름 위로

오른쪽 패널에서 **값** 묶음을 **이름** 위로 올린 모습이다. 지금 화면에서 PI의 첫 값 칸은 패널 위에서 두 번째 묶음에 있다.

![왼쪽: 지금 이름 다음 값. 오른쪽: 값 다음 이름](../reviews/assets/477-properties-edit-mockups/01-now-values-first-pi.png)

칸을 누르면 기존 값 전체를 선택하는 개선은 시안에 넣지 않았다. 세 안 모두 키보드나 더블클릭으로 열 때 첫 칸만 전체 선택한다. 포인터로 다른 칸을 누르면 지금처럼 커서만 놓인다.

## SDK 변경이 필요한 부분

- 대화상자를 흐리지 않거나 옮기거나 대상 소자 옆에 놓는 것: `ui.Dialog`는 `open`·`onOpenChange`·`title`·`description`·`children`·`actions`·`size`만 받고 위치·배경을 바꾸는 속성이 없다(SDK 0.37.0). 다에서 대상 소자를 보면서 고치려면 SDK 변경이 필요하다.
- 팝오버의 높이 제한과 스크롤은 플러그인 쪽 내용에서 정할 수 있어 SDK 변경이 필요 없다. 놓는 쪽은 `side`로 정하고 SDK가 공간에 맞춰 뒤집는다.

## 실행 단축키 후보

단축키는 만들지 않았다. Litzio `86d79131e`의 코드에서 확인한 결과다.

- 창 전체의 `keydown` 처리(`apps/editor/src/App.tsx`): `Ctrl+/`(명령 찾기), `Ctrl+S`, `Ctrl+Shift+Y`(비서), Desktop의 `Ctrl+W`·`Ctrl+Shift+T`, `F11`(전체화면), 입력 밖의 `PageUp`·`PageDown`·`Space`·`Home`·`End`(문서 스크롤), 문서 탭이 활성일 때 편집 칸 밖의 `Ctrl+Z`·`Ctrl+Y`. `F5`와 `Ctrl+Enter`는 없다.
- `Ctrl+Enter`: Litzio 문서의 공용 속성 양식(`PROPERTY_APPLY_SHORTCUT`)과 문서 편집기(`Mod-Enter`)가 그 안에 초점이 있을 때만 쓴다. LitzSim 화면에서는 쓰이지 않는다.
- `F5`: `apps/editor/src`에 처리기가 없다. Desktop은 `Menu.setApplicationMenu(null)`로 메뉴를 두지 않아 메뉴 가속키가 없다. HTTP Host를 브라우저로 열면 `F5`는 브라우저 새로 고침이므로 화면이 기본 동작을 막아야 한다. 초점이 LitzSim 화면 밖에 있으면 막을 수 없다.
- LitzSim 편집기는 `F5`·`Ctrl+Enter`를 쓰지 않는다. 도면의 `Enter`는 연결 추천과 이 시안의 편집 시작에 쓴다.

## 미확인 사항

- 사람이 손으로 쓴 시간과 오조작은 재지 않았다. 표의 수는 자동화로 실행한 조작이다.
- 640 px 폭과 어두운 테마, Litzio Desktop 설치본은 찍지 않았다.
- 목록이 펼쳐진 선택 상자의 `Esc`를 실제 키보드로 눌렀을 때의 동작.
- 한글 입력기(IME) 조합 중의 `Enter`.
- 나·다의 취소를 되돌리기 대신 초안 묶음으로 처리하는 방식은 만들지 않았다.
- 시안 브랜치는 `58f7877` 위에 있다. 그 뒤 병합된 #478(왼쪽 패널 폭 조절)과 함께 동작하는지는 확인하지 않았다.

## 시안 코드

브랜치 `spike/477-properties-edit`, 커밋 `4e0e371977c8f61c5e408f0bb4f48a895e5a8682`. 병합하지 않는다. `plugin/properties.jsx`의 값 칸 묶음을 `PartValueFields`로 떼어 패널·팝오버·대화상자가 함께 쓰고, `plugin/editor.jsx`에 임시 전환 선택 상자와 세 안의 진입·적용·취소를 넣었다. `node --test "plugin/*.test.mjs"` 124개가 통과했다.
