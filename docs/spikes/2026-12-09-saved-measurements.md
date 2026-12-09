# 저장되는 측정의 정의와 화면 자리 시안

2026-12-09 · [이슈 #506](https://github.com/litzio/litzsim/issues/506) · 화면 시안 · 소유자 결정 대기.

## 문제

지금 파형 화면에서는 커서 두 개를 놓고 평균·RMS·최소·최대를 읽는다. 리플은 두 수를 빼서 구한다. CLI `measure`도 초 단위 구간을 받으므로 주파수나 종료 시각이 바뀌면 구간을 다시 계산해야 한다. 앞선 CLI 조사에서는 허용대 밖인 마지막 시점을 찾는 데 구간 측정을 15회 더 호출했고, 5개 부하를 비교하면서 사본마다 같은 측정을 반복했다. 저장하는 정의는 한 번 입력한 측정을 매 실행에서 되풀이하고, 실행 비교(#436)와 조건 스윕(#400·#401)에서 무엇을 비교했는지 남긴다. [파형 안내](../guide/waveform.md) · [CLI 사용 마찰 조사](2026-12-09-ux-friction-ai.md)

## 측정 정의

한 줄에는 대상 채널, 측정량, 구간, 선택 한계, 선택 이름이 들어간다. 내부 ID는 결과 연결에, 이름은 화면 표시와 사용자 식별에 쓴다. 기준은 회로 소자 ID를 지정하며, 입력할 때 채널의 단위로 한계를 받되 SI 값으로 저장한다. 처음에는 평균·RMS·최소·최대·리플(최대−최소)과 상한 이하 비교를 다룬다. 같은 단위의 하한이나 허용대를 추가할 수 있도록 비교 연산과 숫자를 분리한다.

지금 코어는 원본 행 사이를 직선으로 이어 평균·RMS를 적분하고 최솟값과 최댓값을 구한다. 불연속 경계와 시작·끝의 한쪽 극한은 기존 규칙을 따른다. 그래프 표시용 다운샘플과 커서가 가리키는 최근접 행은 이 통계의 입력과 다르다. 결과에는 단위와 실제 구간을 붙이고, 전압 리플은 Vpp로 표시한다. [코어 통계](../../crates/litzsim-core/src/waves.rs) · [CLI 조회 안내](../guide/runs.md)

확장할 때는 같은 줄 구조에 측정량별 입력을 더한다. 오버슈트에는 기준값 또는 지령, 정착 시간에는 기준값·허용대·이벤트·최소 유지 시간, THD에는 기본파 기준과 계산 조건이 필요하다. 전력·역률은 전압과 전류 두 채널과 방향을 받는다. 한 채널의 꼬리 구간을 재는 시안은 이 지표들을 계산하지 않는다. [관련 #437](https://github.com/litzio/litzsim/issues/437) · [관련 #402](https://github.com/litzio/litzsim/issues/402)

## 마지막 N주기

| 기준 | 현재 코어에서 얻을 수 있는 값 | 구간 제안 |
| --- | --- | --- |
| 고정 PWM | `pwm`, `dutyPwm`, `digitalPwm`의 해석 시 숫자로 확정한 `frequency_Hz`. 제어기의 PWM 동기 설정도 기준 ID를 받아 이 값을 쓴다 | 마지막 원본 파형 시각을 $t_e$로 놓고 $[t_e-N/f,t_e]$. 계통·스위칭 기준 모두 같은 규칙으로 주기의 임의 위상에서 시작하는 정수 주기 길이의 구간을 쓴다 |
| 캐리어·사인 전원 | `carrier`와 `sine`의 `frequency_Hz`. 위상과 캐리어 파형은 소자 설정에 있다 | PFC에서 `Vac` 50 Hz와 `Car1`·`Car2` 62.5 kHz 중 사용자가 고른다. 예를 들어 1주기는 각각 20 ms, 16 µs다. 같은 주파수의 두 캐리어도 ID를 보존한다 |
| 가변 주파수·위상천이 PWM | `phaseShiftPwm`은 A/B 주기 시작에서 주파수 지령을 읽고 제한한 뒤 다음 경계를 예약한다. 설정에 있는 최솟값·최댓값은 실행 중 실제 주파수 이력이 아니다 | 나중에 A/B 주기 경계 $t_i$를 실행에 기록한다. 마지막 완료 경계 $t_k$와 $t_{k-N}$ 사이를 사용하고 끝의 미완료 주기는 제외한다. 결과에 적용 주파수 범위와 유효 평균 $N/(t_k-t_{k-N})$를 표시한다. 경계 이력이 없는 실행은 계산 불가로 표시한다 |
| 기준 없음 | 임의 신호나 부하를 주기 기준으로 판정하는 계약이 없다 | 사용자가 시작·끝 초를 직접 입력한다. 주기 정의에서 기준이 없어졌으면 기준을 다시 고르도록 표시한다 |

수식으로 입력한 주파수는 실행 스냅샷의 계산값을 쓴다. 결과에 기준 ID·종류·주파수와 구간의 두 끝점을 붙인다. 기존 `measure.frequency_Hz`는 커서 간격의 역수다. 100 kHz의 20주기를 주면 이 필드는 5 kHz다. 실행 길이보다 구간이 길면 전체 N주기를 확보할 수 없으므로 값을 만들지 않는다. 소유자가 계통의 영교차처럼 기준과 같은 위상의 경계를 원한다면 끝점 규칙을 따로 정해야 한다. [회로 형식](../guide/file-format.md) · [고정 동기 시계](../../crates/litzsim-core/src/solver/control.rs) · [가변 주기 예약](../../crates/litzsim-core/src/solver/phase_shift_pwm.rs)

## 저장 위치

현재 `.litzsim`은 v16이다. 코어는 선언되지 않은 필드를 거절하며 회로 `revision`은 정규화한 문서 전체의 SHA-256, `diskRevision`은 저장된 원문 바이트의 SHA-256이다. 편집기는 이 비교로 미저장을, 파형 화면은 실행 revision과 작업본 revision의 차이로 이전 결과를 표시한다. 백그라운드 실행은 접수 시 작업본을 `runs/<id>/circuit.litzsim`에 저장한다. 직접 `run FILE OUT`은 지정한 파형 파일과 JSON 결과를 만든다. [파일 형식](../guide/file-format.md) · [스냅샷 저장](../../crates/litzsim/src/runs.rs) · [문서 revision](../../crates/litzsim-core/src/circuit/mod.rs) · [파형 상태](../../plugin/rules.js)

| 선택 | 버전·revision과 이전 결과 | CLI와 파일 공유 | 실행 스냅샷과 Git |
| --- | --- | --- | --- |
| 회로 안의 선택 항목 | 새 포맷 버전과 읽기 호환 정책이 필요하다. 현재 방식으로 직렬화하면 측정만 바꿔도 두 revision이 바뀐다. 기존 이전 결과 표시로는 측정 편집에도 결과가 낡아 보인다. 회로 해석 입력이 같은 경우를 구분하려면 해석 입력의 별도 식별자나 분리된 상태 판정이 필요하다 | `inspect`와 `apply`에서 같은 회로를 읽고 고친다. 회로 파일 한 개를 넘기면 정의가 따라간다 | 백그라운드 실행의 기존 회로 스냅샷 직렬화에 정의가 포함된다. Git에서는 회로 diff에 측정 행도 들어간다 |
| 회로 옆의 별도 파일 | `.litzsim`은 v16을 유지한다. 별도 포맷 버전과 측정 세트 revision을 두면 회로 revision은 유지된다. 지난 파형에 새 정의를 적용할 수 있고, 당시 정의와 현재 정의의 차이를 따로 표시할 수 있다 | CLI에 파일 탐색·명시적 지정·동시 편집 충돌 처리를 추가할 수 있다. 상대에게 회로와 정의 파일 두 개를 보내야 한다. 이름 변경이나 복사 때 짝을 유지하는 규칙이 필요하다 | 접수 때 파일을 검증해 명시적으로 복사해야 실행에 정의가 남는다. Git에서는 회로와 측정 diff가 파일별로 보인다 |
| 화면 저장소 | 회로 형식과 두 revision에 변화가 없다. 화면 쪽에 정의 변경 시점을 별도로 기록해야 실행 당시와 비교할 수 있다 | 현재 CLI의 파일 인수만으로 읽거나 고칠 수 없고 회로를 전송해도 따라가지 않는다. 화면과 CLI가 같은 정의를 쓰려면 공유 가능한 파일 계약이 필요하다 | 현재 회로 스냅샷이나 Git에 들어가지 않는다. 시안의 임시 보관과 화면 간 공유에 쓸 수 있다 |

## CLI 계약 초안

회로 안이면 `inspect`에 정의 목록을 노출하고 `apply --expect REV`의 추가·수정·삭제 연산으로 다룬다. 회로 옆이면 정의 파일을 경로로 지정하는 별도 읽기·쓰기 명령과 정의 파일 revision을 둔다. 둘 다 GUI에서 같은 코어 검증과 측정을 호출한다. 시작할 때 회로·정의 revision과 정의 목록을 고정한다. 완료 응답에는 행별 상태를 넣는다. 한계 초과는 행의 실패이며 해석은 완료 상태다.

```json
{"id":"out-ripple","channel":"VC_V","metric":"ripple","window":{"kind":"lastCycles","referencePart":"PWM","count":20},"limit":{"op":"lte","value":0.05}}
```

```json
{"state":"completed","measurements":[{"id":"out-ripple","value":0.00364562,"unit":"Vpp","from_s":0.0118,"to_s":0.012,"reference":{"part":"PWM","frequency_Hz":100000},"status":"passed"}]}
```

백그라운드 `status`와 단독 `run`의 완료 응답도 같은 행을 쓴다. 지난 실행은 보관된 정의로 재현하거나 현재 정의를 명시해 같은 파형에서 다시 계산한다. 결과에는 적용한 정의 revision을 함께 내보낸다. 재계산은 원래 결과를 보존한다. 단독 `run`의 파형만 남아 있고 기준·정의 스냅샷이 없다면 초 단위 구간은 다시 잴 수 있으나 주기 구간은 해당 실행의 기준 자료가 필요하다.

## 값과 판정을 보류하는 경우

| 상황 | 표의 표시와 다음 동작 |
| --- | --- |
| 실행 전·계산 중 | 값 칸은 —, 상태는 값 대기. 이전 회로의 완료값을 계속 보여 주는 경우 이전 실행임을 표시한다 |
| 요청 구간이 기록보다 김 | 값 칸은 —, 구간 부족. 요청한 주기 수, 기준, 실제 기록 길이를 보여 주고 실행을 늘리거나 주기 수를 줄일 수 있게 한다. 현재 코어가 일부 구간을 잘라 주는 동작을 이 계약에서는 쓰지 않는다 |
| 채널 이름 변경·삭제 또는 기록 끔 | 옛 정의 이름을 남기고 대상 신호 없음. 이름을 비슷하게 맞춰 다른 채널을 고르지 않는다. 동일 편집에서 확인한 소자 이름 변경 영수증으로 참조를 함께 바꾸는 방법은 별도로 검토한다 |
| 기준이 없어짐 또는 실행 이력에 주기 자료 없음 | 값 칸은 —, 기준 없음 또는 계산 불가로 표시한다. 해당 실행의 스냅샷을 우선한다 |
| 구간이 아직 과도 상태 | 입력 구간의 수치 자체는 재현할 수 있다. 초기에는 ‘정착 미확인’을 결과에 노출한다. 정상상태를 요구하는 정의는 판정을 보류하고, 나중에 명시된 허용대·유지 기간을 검증한 경우에만 정상상태 판정을 붙인다. PFC의 계통 주기 검증과 스위칭 주기 통계는 따로 판단한다 |


## 실제 Host에서 시험한 세 자리

Windows Edge를 창 모드로 띄워 Litzio HTTP Host의 실제 화면을 조작했다. Host는 별도 worktree의 `71c6ff008`(SDK 0.40.0)에서 production 웹 자산을 빌드해 실행했다. 이전 실제 Host 시안과 같은 밝은 테마와 배율 1을 썼다. 기본 뷰포트는 1440×900 px이며 파형은 폭 660 px, 회로는 폭 1000 px에서도 확인했다. 공개 캡처에서는 경로가 나오는 Host 맨 위 40 px를 제외했다.

`examples/buck.litzsim` 사본은 입력 12 V, 듀티 5/12의 PWM 100 kHz, L1 100 µH와 전류 기록, C1 100 µF, R1 5 Ω으로 맞췄다. 종료 12 ms와 해석 간격 250 ns로 실행했다. PFC는 동봉 `examples/pfc.litzsim`을 그대로 실행했다. 파형에는 저장된 원본 결과를 썼다.

같은 빌드의 **측정 시안** 선택 상자로 이동했다. 세 안에서 **측정 추가 → 대상 신호 VC_V → 리플 → PWM 마지막 20주기 → 상한 50m → 추가**로 저장했다. 벅의 시안은 단일 기준 PWM과 기본 측정량 리플을 채워 둔다. 여러 기준이 있는 PFC에서는 사용자가 기준을 고른다. 상한의 단위는 선택한 채널 옆에서 확인할 수 있다. 행을 선택하거나 왼쪽 보기에서 측정량을 누르면 같은 입력 칸에서 적용·삭제할 수 있다.

| 안 | 진입과 값 읽기 | 관찰 |
| --- | --- | --- |
| 1. 파형 아래 | 그래프 아래 **저장 측정**에서 추가하고 바로 표를 읽는다. **커서**는 임시 A–B 통계이며 아래의 별도 표에 나온다 | 파형과 실제 구간을 같은 화면에서 본다. R1을 고치려면 회로로 돌아간다. 측정 표를 펼치면 플롯 높이가 줄고 좁은 창에서는 기준과 판정 열이 오른쪽으로 밀린다 |
| 2. 왼쪽 측정 신호 | 왼쪽 **측정 신호**를 열어 소자 기록·계측기 아래 **측정 추가**를 누른다. 저장 정의는 기록 채널 이름 아래에 모인다 | 회로를 보며 값을 읽고 다시 실행한다. 기본 패널 폭에서는 입력이 여러 줄로 쌓여 추가 단추까지 스크롤해야 하고, 각 채널에 측정이 여러 개면 아래쪽 채널이 밀린다 |
| 3. 도면 아래 | 아래 띠의 **측정 추가**를 누르면 입력과 표가 펼쳐진다. 접으면 같은 띠에서 값과 판정을 나란히 읽는다 | 펼친 표에서 기준과 시간까지 확인하고, 접은 채로 두 수의 변화를 읽을 수 있다. 여덟 줄을 펼치면 도면이 세로로 줄고, 접으면 여덟 값 중 오른쪽 값은 가로로 넘겨야 한다 |

표와 도면·플롯은 겹치지 않는다. 아래 수치는 1440×900 px에서 개별 캔버스의 CSS 높이와 편집기 도면 폭을 잰 값이다.

| 안 | 관측한 공간 |
| --- | --- |
| 1 | 저장 측정 숨김 678 px, 8개 접힘 614 px, 8개 펼침 372 px. 펼치면 숨김 대비 306 px 줄었다. 커서 표는 끈 상태로 쟀다 |
| 2 | 도면 높이 704 px. 첫 실행 전, 1개, 8개에서 같았다. 측정 신호 패널과 속성 패널을 같이 열었을 때 도면 너비는 766 px였다 |
| 3 | 도면 높이 659 px(접힘), 542 px(1개 펼침), 394 px(8개 펼침). 이 화면에서 결과 띠를 숨겼을 때의 704 px에 비해 각각 45, 162, 310 px 줄었다 |

### 캡처

| 장면 | 1. 파형 아래 | 2. 왼쪽 측정 신호 | 3. 도면 아래 |
| --- | --- | --- | --- |
| 첫 실행 뒤, 정의 없음 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-empty.png) | [보기](../reviews/assets/506-saved-measurements-mockups/02-buck-empty.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-empty.png) |
| VC 리플 입력 중 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-adding.png) | [입력](../reviews/assets/506-saved-measurements-mockups/02-buck-adding.png) · [추가 단추까지 스크롤](../reviews/assets/506-saved-measurements-mockups/02-buck-adding-submit.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-adding.png) |
| 50 mV 이하 · 통과 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-pass.png) | [보기](../reviews/assets/506-saved-measurements-mockups/02-buck-pass.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-pass.png) |
| 1 mV 이하로 바꿈 · 실패 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-fail.png) | [보기](../reviews/assets/506-saved-measurements-mockups/02-buck-fail.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-fail.png) |
| R1을 6 Ω으로 고친 뒤 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-rerun.png) | [보기](../reviews/assets/506-saved-measurements-mockups/02-buck-rerun.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-rerun.png) |
| 8개 측정 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-eight.png) | [보기](../reviews/assets/506-saved-measurements-mockups/02-buck-eight.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-eight.png) |
| 좁은 창 | [보기](../reviews/assets/506-saved-measurements-mockups/01-buck-narrow.png) | [보기](../reviews/assets/506-saved-measurements-mockups/02-buck-narrow.png) | [보기](../reviews/assets/506-saved-measurements-mockups/03-buck-narrow.png) |

| 다른 관찰 | 캡처 |
| --- | --- |
| 현재 커서 표에서 R1 변경 후 두 수 읽기 | [커서 A–B](../reviews/assets/506-saved-measurements-mockups/00-cursor-baseline.png) |
| 마지막 2,000주기는 20 ms로 벅 실행 길이 12 ms보다 길어 값이 비어 있다 | [아래쪽 행](../reviews/assets/506-saved-measurements-mockups/01-buck-long-and-missing.png) |
| `VC`를 `VC_output_capacitor_at_load_bus`로 이름을 바꾸고 실행했다 | [긴 이름과 없는 대상](../reviews/assets/506-saved-measurements-mockups/01-buck-long-and-missing.png) · [긴 이름](../reviews/assets/506-saved-measurements-mockups/02-buck-long-channel.png) · [없는 대상](../reviews/assets/506-saved-measurements-mockups/02-buck-missing-signal.png) · [도면과 표](../reviews/assets/506-saved-measurements-mockups/03-buck-long-and-missing.png) |
| 파형의 저장 측정과 커서 | [두 값으로 접힌 표](../reviews/assets/506-saved-measurements-mockups/01-buck-collapsed.png) · [커서 표와 함께](../reviews/assets/506-saved-measurements-mockups/01-buck-with-cursors.png) |
| 아직 실행하지 않은 회로 | [왼쪽 보기](../reviews/assets/506-saved-measurements-mockups/02-buck-no-run.png) · [아래 띠](../reviews/assets/506-saved-measurements-mockups/03-buck-no-run.png) |
| 정의는 저장돼 있고 조회할 실행을 보관 폴더로 옮긴 뒤 | [왼쪽의 값 대기](../reviews/assets/506-saved-measurements-mockups/02-buck-pending.png) · [아래 띠의 값 대기](../reviews/assets/506-saved-measurements-mockups/03-buck-pending.png) |

PFC의 `Cdc_V`를 같은 실행에서 재었다. `Vac` 50 Hz의 마지막 1주기(120–140 ms)에서는 **43.775 Vpp**, `Car1` 62.5 kHz의 마지막 20주기(139.68–140 ms)에서는 **4.43201 Vpp**였다. 선택 상자는 `Car2` 62.5 kHz도 별도 기준으로 표시했다. 140 ms 끝부분에서 구간 길이를 달리한 측정값이며 정상상태를 판정하지 않았다.

| PFC 장면 | 1. 파형 아래 | 2. 왼쪽 측정 신호 | 3. 도면 아래 |
| --- | --- | --- | --- |
| 기준 소자 선택 | [Car1](../reviews/assets/506-saved-measurements-mockups/01-pfc-switching-choice.png) | [Car1](../reviews/assets/506-saved-measurements-mockups/02-pfc-switching-choice.png) | [Vac](../reviews/assets/506-saved-measurements-mockups/03-pfc-grid-choice.png) · [Car1](../reviews/assets/506-saved-measurements-mockups/03-pfc-switching-choice.png) |
| 두 기준과 실제 구간 | [결과](../reviews/assets/506-saved-measurements-mockups/01-pfc-results.png) | [결과](../reviews/assets/506-saved-measurements-mockups/02-pfc-results.png) | [결과](../reviews/assets/506-saved-measurements-mockups/03-pfc-results.png) |

### 조작 수

첫 실행이 끝난 벅에서 회로 화면을 출발점으로 삼았다. 실제 Host에 Playwright로 클릭, 키 입력, 드래그와 선택 상자 값 변경을 전달했다. 파일 열기, 첫 실행, 탭 배치, 시안 전환은 시작 조건을 맞추는 데 썼다. 클릭 수에는 더블클릭의 두 번을 포함한다. 선택 상자 조작은 자동화의 값 선택 한 번을 별도로 세었고, 드래그도 별도로 적었다. 결과를 읽기 위한 클릭은 없다.

| 화면 | 클릭 | 선택 상자 선택 | 키 입력 | 드래그 | 회로↔파형 전환 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 현재 커서 표 | 14 | 0 | 2 | 2 | 3 |
| 1. 파형 아래 | 13 | 3 | 9 | 0 | 3 |
| 2. 왼쪽 측정 신호 | 11 | 3 | 9 | 0 | 0 |
| 3. 도면 아래 | 11 | 3 | 9 | 0 | 0 |

커서 쪽은 그래프 하나를 만들어 VC와 L1 신호를 넣고 커서 두 개를 끝 구간에 끌었다. 포인터로 맞춘 약 200 µs 구간과 커서 위치가 다음 실행에도 유지됐다. R1을 5 Ω에서 6 Ω으로 바꾸고 재실행한 뒤 표에서 L1 평균 **833.288 mA**를 읽고 VC의 최대 5.00177 V에서 최소 4.99811 V를 빼 **약 3.66 mVpp**를 얻었다. 시안 셋은 각각 같은 두 측정을 한 번 추가하고 저항을 고쳐 재실행했다. 3안에서는 두 줄을 만든 뒤 띠를 접었다. 세 자리에서 **3.6629 mVpp, 833.288 mA**를 확인했다. 50 mV 이하는 통과했고 같은 실행에서 상한을 1 mV 이하로 고치자 실패했다. 새 회로의 첫 세팅과 반복 실행의 차이를 구분해 기록했으며, 사람이 손으로 수행한 시간은 재지 않았다.

### SDK 범위와 미확인 사항

- 시안은 공개 `ui.Button`, `ui.Input`, `ui.Select`, `ui.Status`, `ui.DataTable`과 공용 토큰을 사용한다. 읽는 표에서 행을 고르고 별도의 입력 줄에서 수정한다. 표 안 셀 편집, 판정 칸의 상태 부품, 좁은 폭에서 주요 열을 고정하거나 열을 줄이는 밀도 설정은 공개 표 부품에 추가 계약이 필요하다.
- 좁은 1·3안의 공개 표는 가로와 세로 스크롤이 생긴다. 첫 화면에서 상태가 보이지 않을 수 있다. 2안의 긴 채널 이름은 줄이 바뀌고, 기준 선택 상자에는 긴 기준 이름이나 주파수 끝이 잘릴 수 있다. 선택 목록과 결과 줄에서 기준을 다시 읽을 수 있다.
- 고정 주기 구간과 최대−최소는 화면 시안에서만 조합했다. 다음 구현에서는 공통 코어가 정의·구간 해석·판정을 맡는다. 시안의 정의는 Host 임시 저장소에 회로 경로별로 남는다. 스냅샷은 기준 주파수 조회에만 사용하며 정의를 쓰지 않는다. 파일 형식과 공개 CLI는 그대로다.
- 시안의 대상 목록과 단위는 완료한 실행의 기록 채널에서 얻는다. 그 실행이 없으면 값 대기 상태에서 상한의 단위도 사라진다. 넓은 벅 캡처에서 단자와 전압계 극성, 파형의 눈금과 범례를 읽을 수 있었다. PFC 도면은 양쪽 패널을 열고 최소 확대율 25%를 쓰면 일부가 가로로 밀린다. 첫 실행 전 새 정의 입력, 여러 화면의 동시 변경 충돌, 다른 PC로 이식, 가변 주파수, 직접 초 구간, 정상상태 검사와 뒤에 올 지표는 확인 범위 밖이다. 어두운 테마와 Desktop 설치본, 사람의 입력 시간과 오조작은 확인하지 않았다.

## 시안 코드

`spike/506-saved-measurements` · `521eb1f327a6f4d6b0d9959cb4642b9b192e8b19`. `cargo xtask plugin`으로 Windows GNU 꾸러미를 만들었다. `node --test "plugin/*.test.mjs"`는 138개 통과했다. 시안 코드는 병합하지 않는다.
