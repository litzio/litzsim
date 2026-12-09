# 값을 변수로 만들기 진입 시안

2026-12-10 · [이슈 #511](https://github.com/litzio/litzsim/issues/511) · 화면 시안 · 소유자 결정: 다.

## 문제

4상 회로에서 `L1`–`L4`의 인덕턴스 100 µH를 `L_ph`로 묶으면 이후에는 변수 한 줄을 고쳐 네 소자에 반영할 수 있다. 현재는 왼쪽 변수 표에서 이름과 값을 추가한 다음 값을 다시 편집해야 한다. #510의 공통 값 칸으로 한 번에 참조를 넣을 수 있지만 변수 정의와 참조 연결은 각각 적용된다. 이 시안은 선택한 소자와 값에서 시작해 정의와 참조를 같은 편집으로 적용하는 세 가지 진입 방식을 비교한다.

![기준 화면에 L1부터 L4까지 선택했을 때 나오는 공통 값 칸](../reviews/assets/511-extract-variable-mockups/base-inductors.png)

## 시험 조건

- Litzio `origin/master`의 `2742d61997342fff652eb4ebafea41f56cd8cbc6`에서 별도 작업 트리와 격리된 HTTP Host를 실행했다. 이 Host의 SDK는 0.42.0이다. 화면은 Windows Edge의 보이는 창, 콘텐츠 1440×900 px, 밝은 테마, 탐색기 접힘, 도면 56%다.
- `examples/buck-dual-loop.litzsim`의 시험 사본에 저항 `R1`과 `L2`–`L4`를 더하고 네 인덕턴스를 100 µH로 맞췄다. 복수 선택의 비교용 배치다. 다른 사본에서는 `L4`만 120 µH로 바꿨다. 기존 변수 `L_same`과 `L_other`는 각각 100 µH, 120 µH다.
- 기준 화면과 개별 값 칸 경로는 #510 병합 직후 `a745d17`을 설치해 확인했다. 세 안과 공통 값 칸으로 참조를 넣는 경로는 같은 시안 빌드의 선택 상자로 전환했다. 적용 뒤에는 변수 보기를 직접 열었다. 저항은 표의 사용처를 눌러 도면에 다시 표시했다.

## 세 안의 동작

| 안 | 시작 | 이름을 쓰고 적용 |
| --- | --- | --- |
| 가. 값 칸의 단추 | 오른쪽 단일·공통 값 칸의 **ƒx** 단추. **상시**와 **포인터·초점** 모드를 비교했다. 소자 옆의 28 px 값 칸에도 같은 단추를 넣어 밀도를 확인했다. | 바로 아래에 이름 칸을 열어 초점을 옮긴다. 이름을 입력하고 `Enter`로 적용한다. |
| 나. 이름 입력 | 값 칸에 새 이름을 입력한다. 검사가 끝나면 `L_ph 없음 · 100 µH로 만들기`를 칸 아래에 표시한다. 오른쪽 단일·공통 칸과 소자 옆 팝오버에서 동작한다. | 제안을 누르거나 `Enter`로 제안을 확인한 뒤 `Enter`를 한 번 더 누른다. `L_ph = 150u`를 보내면 150 µH로 만드는 제안이 뜬다. |
| 다. 도면 우클릭 | 선택한 소자의 우클릭 메뉴 네 번째 항목 **값을 변수로 만들기…**를 누른다. 누른 소자 옆에 선택한 소자들이 함께 가진 숫자 값 칸이 나온다. | 첫 값에 선택 표시가 있고 초점은 이름 칸에 있다. PI에서는 다섯 값 중 하나를 고른 뒤 이름을 쓰고 `Enter`를 누른다. |

### 안별 캡처

| 안 | 대상 | 진입 직전 | 이름 입력 중 | 적용 후 |
| --- | --- | --- | --- | --- |
| 가 | 저항 R1 | [시작 전](../reviews/assets/511-extract-variable-mockups/a-resistor-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/a-resistor-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/a-resistor-after.png) |
| 가 | 인덕터 L1–L4 | [시작 전](../reviews/assets/511-extract-variable-mockups/a-inductors-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/a-inductors-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/a-inductors-after.png) |
| 가 | PI_V · 값 5개 | [시작 전](../reviews/assets/511-extract-variable-mockups/a-pi-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/a-pi-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/a-pi-after.png) |
| 나 | 저항 R1 | [시작 전](../reviews/assets/511-extract-variable-mockups/b-resistor-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/b-resistor-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/b-resistor-after.png) |
| 나 | 인덕터 L1–L4 | [시작 전](../reviews/assets/511-extract-variable-mockups/b-inductors-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/b-inductors-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/b-inductors-after.png) |
| 나 | PI_V · 값 5개 | [시작 전](../reviews/assets/511-extract-variable-mockups/b-pi-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/b-pi-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/b-pi-after.png) |
| 다 | 저항 R1 | [우클릭 메뉴](../reviews/assets/511-extract-variable-mockups/c-resistor-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/c-resistor-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/c-resistor-after.png) |
| 다 | 인덕터 L1–L4 | [우클릭 메뉴](../reviews/assets/511-extract-variable-mockups/c-inductors-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/c-inductors-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/c-inductors-after.png) |
| 다 | PI_V · 값 5개 | [우클릭 메뉴](../reviews/assets/511-extract-variable-mockups/c-pi-before.png) | [이름 입력](../reviews/assets/511-extract-variable-mockups/c-pi-naming.png) | [변수 보기](../reviews/assets/511-extract-variable-mockups/c-pi-after.png) |

| 가 · PI 오른쪽 단추 | 나 · PI 소자 옆 제안 | 다 · PI 값 목록 |
| --- | --- | --- |
| ![가의 PI 값 칸에 단추가 다섯 개 보이는 화면](../reviews/assets/511-extract-variable-mockups/a-pi-before.png) | ![나의 PI 팝오버에서 Kp_i 만들기를 제안하는 화면](../reviews/assets/511-extract-variable-mockups/b-pi-popover-offer.png) | ![다에서 PI의 적분 이득으로 바꿔 이름을 입력한 화면](../reviews/assets/511-extract-variable-mockups/c-pi-select-ki.png) |

| 추가 비교 | 캡처 |
| --- | --- |
| 가 · PI 단추 표시 조건 | [포인터가 도면에 있을 때](../reviews/assets/511-extract-variable-mockups/a-pi-hover-hidden.png) · [Kp 칸에 포인터를 올렸을 때](../reviews/assets/511-extract-variable-mockups/a-pi-hover-visible.png) · [소자 옆 28 px 값 칸에 단추 다섯 개](../reviews/assets/511-extract-variable-mockups/a-pi-compact-popover.png) |
| 가 · 이름 초깃값 | [빈 칸](../reviews/assets/511-extract-variable-mockups/a-pi-blank-name.png) · [PI_V_kp를 채우고 선택](../reviews/assets/511-extract-variable-mockups/a-pi-suggested-name.png) |
| 나 · 소자 옆 팝오버 | [진입 직후](../reviews/assets/511-extract-variable-mockups/b-pi-popover-before.png) · [제안](../reviews/assets/511-extract-variable-mockups/b-pi-popover-offer.png) · [적용 후](../reviews/assets/511-extract-variable-mockups/b-pi-popover-after.png) |
| 다 · PI 값 바꾸기 | [Ki를 골라 이름을 작성](../reviews/assets/511-extract-variable-mockups/c-pi-select-ki.png) |

## 조작 수 비교

도면에서 L1–L4 또는 `PI_V`를 선택한 상태에서 시작했다. 포인터 시작점은 각각 `L4`, `PI_V`의 기호 중심이다. 클릭은 왼쪽과 오른쪽을 각각 한 번씩 센다. 글자 하나와 단축키 조합 하나는 각각 키 입력 하나다. 이동 거리는 포인터 시작점과 이동한 각 대상 중심 사이 거리의 합을 반올림했다. 선택에 든 공통 조작과 적용을 확인하기 위해 나중에 변수 보기를 연 조작은 비교에서 제외했다. 기준의 변수 보기 열기는 정의를 입력하는 데 필요하므로 포함했다. 기준에서 네 값을 각각 입력할 때는 도면 빈 곳을 한 번 눌러 복수 선택을 해제했다.

| 경로 | L1–L4 → L_ph 클릭 | 키 | 이동 | PI의 kp → Kp_i 클릭 | 키 | 이동 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 기준 · 변수 표 + 소자별 값 칸 | 11 | 34 | 약 4,955 px | 3 | 17 | 약 1,863 px |
| 기준 · 변수 표 + #510 공통 값 칸 | 3 | 16 | 약 2,012 px | — | — | — |
| 가 · 상시 단추 | 1 | 5 | 약 432 px | 1 | 5 | 약 702 px |
| 나 · 오른쪽 값 칸 | 1 | 7 | 약 346 px | 1 | 7 | 약 627 px |
| 나 · PI 소자 옆 값 칸 | — | — | — | 0 | 7 | 0 px |
| 다 · 우클릭 메뉴 | 2 | 5 | 약 134 px | 2 | 5 | 약 134 px |

나의 소자 옆 경로는 도면에 초점이 있는 상태에서 첫 `Enter`로 팝오버를 열어 Kp 값을 전체 선택한 뒤 `Kp_i`를 썼다. 다는 비교 대상인 인덕턴스와 Kp가 첫 항목이다. Ki로 바꾸는 조작은 값 목록에서 한 번 더 누른다. [기준 L1–L4 개별 입력 결과](../reviews/assets/511-extract-variable-mockups/base-inductors-after.png) · [기준 L1–L4 공통 칸 입력 결과](../reviews/assets/511-extract-variable-mockups/base-common-after.png) · [기준 PI 결과](../reviews/assets/511-extract-variable-mockups/base-pi-after.png)

## 공통으로 정한 동작

| 상황 | 시안에서 적용한 선택 | 비교 근거 |
| --- | --- | --- |
| 새 이름 | 가·다는 빈 칸으로 열고, 나는 값 칸에 입력한 이름을 쓴다. | 가에서 `PI_V_kp`를 채우고 선택한 모습도 확인했다. 목표 이름 `Kp_i`, `L_ph`에는 소자의 식별자가 그대로 들어가지 않아 시안의 기본 이름 칸을 비웠다. |
| 혼합 값 | 가·다에서는 이름 칸을 잠그고 이유를 표시한다. 나의 기본 제안도 막으며, 명시적으로 `L_ph = 150u`를 쓴 경우에 150 µH로 맞추는 제안을 보인다. | 100 µH와 120 µH를 섞은 화면에서 차단 문구는 기존 값이 보존됨을 알린다. 대입 제안은 적용 전에 150 µH를 보여 주지만, 정의 추출과 네 값 변경을 한 조작에 담는다. 시안의 기본은 차단이다. [가 · 차단](../reviews/assets/511-extract-variable-mockups/a-mixed-blocked.png) · [나 · 명시해서 만들기](../reviews/assets/511-extract-variable-mockups/b-mixed-explicit-offer.png) · [나 · 150 µH로 적용](../reviews/assets/511-extract-variable-mockups/b-mixed-explicit-after.png) |
| 기존 이름 | 값이 같으면 정의를 재사용해 참조만 건다. 값이 다르면 그 이름의 현재 계산값과 다른 이름을 쓰라는 안내를 표시한다. | 100 µH의 `L_same`을 쓰자 기존 변수 한 행에 네 사용처가 연결됐다. 120 µH의 `L_other`에는 값 차이가 표시됐다. [같은 값](../reviews/assets/511-extract-variable-mockups/a-existing-same.png) · [다른 값 · 가](../reviews/assets/511-extract-variable-mockups/a-existing-different.png) · [다른 값 · 나](../reviews/assets/511-extract-variable-mockups/b-existing-different.png) |
| 잘못된 이름 | 코어가 준 오류를 칸 아래에 표시한다. | 예약 이름 `pi`에 `Invalid or reserved variable name`과 원인·위치가 표시됐다. 이름을 고치기까지 편집을 적용하지 않았다. [코어 오류](../reviews/assets/511-extract-variable-mockups/a-invalid-core-name.png) |
| 기존 변수나 수식 | 해당 칸에서 이 동작을 숨긴다. | `R1`에 `2*1.1k`를 넣자 가의 단추가 사라졌다. 생성 뒤 `L_ph`를 참조하는 인덕턴스 칸에서도 사라졌다. [수식 참조](../reviews/assets/511-extract-variable-mockups/a-resistor-formula-no-button.png) · [변수 참조](../reviews/assets/511-extract-variable-mockups/a-inductors-after.png) |
| 생성 직후 | 왼쪽 보기를 유지하고, 값 칸에 참조 이름을, 하단 상태 줄에 변수 이름과 **왼쪽 변수 보기에서 확인**을 표시한다. | `L_ph`를 만든 직후에는 도면의 설정값 100 µH와 오른쪽의 `L_ph`가 함께 보였다. 변수 보기를 열면 네 사용처가 보인다. [변수 보기 닫힘](../reviews/assets/511-extract-variable-mockups/a-inductors-variable-closed.png) · [변수 보기 열림](../reviews/assets/511-extract-variable-mockups/a-inductors-after.png) |
| 적용과 되돌리기 | 새 정의는 `setVariable`과 대상들의 `setParameter`를 한 묶음으로 적용한다. | 각 안에서 한 번 되돌린 뒤 변수 행이 사라지고 값 칸이 원래 값으로 돌아왔다. 숫자 원본 0.0001은 변수 표 수식/값 열에서 그대로 보이며 계산 결과는 100 µ로 표시된다. [되돌리기 한 번](../reviews/assets/511-extract-variable-mockups/a-inductors-one-undo.png) |

## 화면에서 확인한 장점과 약점

- **가.** 상시 단추는 각 값에서 바로 찾을 수 있다. 인덕터 공통 칸에는 두 개, PI 값에는 다섯 개가 붙었다. 포인터·초점 모드는 시각적으로 덜 빽빽했지만 단추 자리를 미리 남겨 값 칸 폭은 상시 모드와 같다. 소자 옆 PI 팝오버에도 다섯 개가 반복된다. 오른쪽 패널 경로는 PI에서 약 702 px의 이동이 들었다.
- **나.** 평소 패널은 기준 화면과 같은 밀도다. 시험한 이름과 값으로 한 줄 제안이 표시됐다. 처음 보는 화면에 이 동작을 알려 주는 표시는 없었다. 키보드로는 첫 `Enter` 뒤에 같은 제안이 보이며 두 번째 `Enter`를 안내하는 별도 표시는 없다. PI 소자 옆 팝오버에서는 포인터 이동 없이 적용했다. 제안이 들어갈 때 아래 값과 갱신 시점이 내려갔다.
- **다.** 메뉴는 한 단계이며 회전·반전 세 항목 다음에 추출이 있다. 그 항목까지 가야 발견할 수 있다. PI에서 이름까지 포함한 목록 내용은 약 163×188 px였고 오른쪽 제어 배선과 주변 기호를 가렸다. 값 하나인 저항의 목록 내용은 약 102×60 px였다. 목록의 값 선택과 이름 칸의 자주색 초점 테두리는 동시에 보였다.
- 검토한 캡처에서 입력 중인 이름과 값의 초점 테두리, PI의 다섯 항목, 혼합·중복·코어 오류 문구를 읽을 수 있었다. 변수 보기가 열리면 도면 영역이 줄어 주변 기호나 배선 일부가 영역 밖으로 나갔다. PI 도면은 기호와 이름을 표시하며 Kp 숫자는 속성·변수 표에서 확인했다.

## SDK 변경이 필요한 부분

세 안은 SDK 0.39.0에서 제공하는 공개 `Button`, `Input`, `Select`, `ContextMenu`, `Popover` 및 공용 토큰으로 구성했다. 최소 SDK는 0.39.0이다. SDK 0.42.0을 포함한 시험 Host에서 별도 SDK 변경 없이 동작했다.

## 미확인 사항

- 첫 사용자의 발견 시간과 오조작률, 실제 손 조작 속도, 한글 입력기 조합 중의 `Enter`, 좁은 창과 어두운 테마, Desktop 설치본, SDK 0.39.0 Host에서 재실행.
- 같은 숫자로 묶기 전후 도면 레이블은 대조했다. 시험 사본의 전력변환 해석 파형과 실행시간은 재측정하지 않았다.
- 혼합값에서 별도 값 칸을 여는 배치는 비교하지 않았다. 나에서 기존 칸에 이름과 값을 함께 쓰는 방식으로 값 선택을 시험했다.

## 시안 코드와 검증

브랜치는 [spike/511-extract-variable](https://github.com/litzio/litzsim/tree/spike/511-extract-variable), 커밋은 `7c44a5f635f97999c362afeea3ba2733d78fba0c`다. 시안 코드는 병합하지 않는다. Windows GNU에서 `cargo xtask plugin`으로 패키지를 만들었고 `node --test "plugin/*.test.mjs"` 143개가 통과했다.
