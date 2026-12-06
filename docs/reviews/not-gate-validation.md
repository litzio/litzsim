# NOT 게이트 검증

이 문서는 [#344](https://github.com/litzio/litzsim/issues/344)의 `not` 블록 검증 기록이다. 검증 조건과 수치 기준은 이슈에서 결과를 보기 전에 고정했다.

- 시험: [`tests/not_gate.rs`](../../crates/litzsim-core/tests/not_gate.rs)
- PLECS 진리값 확인: [`not-gate/plecs_not.py`](not-gate/plecs_not.py)
- 두 비교기 대조: [`not-gate/compare_inverted.py`](not-gate/compare_inverted.py)
- 측정일: 2026-12-07

## PLECS 진리값

PLECS Logical Operator 문서는 NOT을 `y = ¬u`로만 적는다. 그래서 PLECS 5.0에 localhost RPC 1080으로 접속해 실제 출력을 확인했다. 확인한 모델은 상수 벡터 → Logical Operator(NOT, 입력 1개) → 출력 포트다.

| 입력 | −2 | −0.5 | −1e−300 | 0 | 1e−300 | 0.5 | 1 | 2 | −0 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| PLECS NOT | 0 | 0 | 0 | **1** | 0 | 0 | 0 | 0 | **1** |

LitzSim `not`은 이 표를 따른다. 입력이 정확히 0일 때만 1을 내고(−0 포함), 그 밖의 값에는 0을 낸다. 시험 `not_outputs_feed_samplers_and_operations_at_their_source_events`가 −0.5, −0, 0, 1e−300, 1을 확인한다.

## 동작 규칙

- **게이트 구동.** `not`의 입력이 게이트를 낼 수 있는 출력이면 NMOS `g`를 구동한다. 해당 출력은 `pwm`·`dutyPwm`·`comparator` 출력, `digitalPwm` `gateA`·`gateB`, 그리고 이것들의 NOT 사슬이다.
  - 코어는 NOT 사슬을 원래 게이트 원천과 반전 여부로 풀어 기존 구동 경로에 넘긴다.
  - 반전 게이트는 원래 게이트와 같은 사건·같은 경계에서 반대로 전환한다.
  - 새 근 찾기·예약 사건·정확 인증 경로는 만들지 않았다.
- **거부.** 연속 신호의 NOT이 `g`를 구동하면 그 NOT의 ID로 거부한다. 진단은 `NOT1 drives Q2.g but inverts CMD.out: a NOT driving a gate requires a PWM, comparator or digital PWM gate output`이다. NOT끼리의 순환은 기존 대수 루프 진단으로 거부한다.
- **초기 상태.** 센서에 의존하는 게이트는 기존 규칙대로 첫 센서 읽기 동안 열려 있다. 그 게이트의 NOT도 함께 열어 두고, 첫 읽기 뒤 원래 게이트와 함께 다시 푼다.
- **일반 신호.** NOT 출력은 샘플러·곱셈 등 기존 신호 블록의 입력으로 쓸 수 있다. 같은 경계에서는 기존의 오른쪽 출력 전파 규칙을 따른다. 연속 신호의 NOT은 매 스텝 평가한다. 근 찾기는 하지 않는다.
- **디지털 PWM 게이트의 NOT.** 원래 게이트처럼 경계 사건 뒤에 갱신한다. 쓰임새도 원래 게이트와 같게 NMOS `g`와 다른 NOT의 입력으로 제한한다. 이 범위를 벗어나면 그 블록의 ID로 거부한다.

## 상보 구동 시험

공통 회로는 반브리지다.

- 10 V 전원과 NMOS 두 개로 구성하고, 중점은 10 Ω을 거쳐 5 V로 돌아간다.
- 두 스위치가 함께 켜지면 전원이 단락되고, 함께 꺼지면 중점이 5 V가 된다. 그래서 어느 쪽 오류든 기록된 스위치 전압에 드러난다.
- 해석 간격은 1 µs(주기의 1/10), 길이는 5주기다.

`assert_complementary`는 수락된 모든 행에서 다음을 확인한다.

- 두 게이트가 (0, 1) 또는 (1, 0)이다.
- 켜진 스위치의 전압은 0, 꺼진 스위치의 전압은 10 V다(±1e−9 V).
- 상측 게이트 에지와 반전한 하측 게이트 에지가 같다.

`assert_stride_invariant`는 `outputStep_s` 1 µs 기록과 전체 기록을 비교한다.

- 경고, 적분 간격, 감사 전환 계수, 작업 계수가 같다.
- 1 µs 기록 행은 전체 기록 행의 부분열이다.
- 감사 비교에서 실행 시간과 CPU 주기는 뺐다.

시험 7개는 `cargo test --release`에서 합계 0.01 s, debug에서 약 0.07 s에 끝난다.

| 시험 | 조건 | 잡는 결함 |
| --- | --- | --- |
| `one_comparator_and_a_not_switch_both_bridge_gates_together` | 비교기 1개 + NOT, 상수 지령 0.15·삼각 캐리어 | 반전 게이트가 한 스텝 늦거나 다른 경계에서 바뀜 |
| `comparator_ties_and_continuous_crossings_switch_both_gates_together` | 삼각파에 지령 0.5·1.0·0.0·램프, 톱니파에 0·1·0.5·램프 | 동률 지속·정점 접촉·연속 교차에서 상측과 하측이 어긋남 |
| `command_step_at_a_sawtooth_reset_switches_both_gates_together` | 톱니파 리셋 시각의 지령 계단 | 리셋과 교차가 겹친 경계에서 반전 게이트가 갱신되지 않음 |
| `pwm_digital_pwm_and_not_chains_switch_both_gates_together` | `pwm`, `digitalPwm` `gateA`, 2단 NOT 사슬 | 디지털 경계 사건 뒤 NOT 갱신 누락, 짝수 반전 처리 오류 |
| `sensor_dependent_inverted_gates_stay_open_for_the_initial_read` | 센서 전압 비교기·센서 듀티 `dutyPwm` | 첫 센서 읽기 전에 반전 게이트가 닫힘 |
| `not_of_a_continuous_signal_cannot_drive_a_gate` | 연속 신호 직접·2단 사슬, NOT 순환, 디지털 NOT → 이득 | 허용되지 않는 구동이 실행되거나 다른 ID로 진단됨 |
| `not_outputs_feed_samplers_and_operations_at_their_source_events` | NOT → 곱셈(×3)·ZOH, 상수 진리값 | 일반 블록 입력에서 NOT 값·전파 시각 오류 |

- 위 결함은 변형으로 확인했다.
  - 초기 열림을 지우면 센서 시험이 실패한다.
  - 디지털 NOT 갱신을 지우면 PWM·디지털 PWM 시험이 실패한다.
- 에지 시각 허용치는 기존 `analog_control.rs`의 `EDGE_TOLERANCE` 1e−12 s를 그대로 썼다. 격자 시각을 누적하면 2.0000000000000005e−5 s 같은 값이 나오므로 1e−15 s는 맞지 않는다. 같은 행에서 상측과 하측 에지가 같은지는 허용치 없이 비교한다.

## 두 비교기 대조

등록 예제 동기 벅에서 고정 PWM과 기존 비교기를 빼고 상측 비교기 `CMP_H`(plus = 지령, minus = 캐리어)를 넣었다. 그 위에 두 변형을 만들었다.

- `not`: 하측을 `NOT(CMP_H)`로 구동한다.
- `swapped`: 하측에 입력을 바꾼 비교기를 둔다.

공통 조건은 다음과 같다.

- 해석 간격 0.1 µs, 200 µs, 감사 끔
- Release CLI

이 표는 기록이며 판정이 아니다.

| 경우 | 변형 | 상측 에지 | 하측 첫 에지 (µs) | 상보 | 행 | 끝 `L1_A` | 끝 `VC_V` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 톱니파 + 상수 0.3 | not | 40 | 3, 10, 13, 20 | 예 | 2,055 | −2.2692 | 6.1936 |
| | swapped | 40 | 3, 10, 13, 20 | 예 | 2,055 | −2.2692 | 6.1936 |
| 삼각파 + 램프 0.2→0.8 | not | 40 | 1.0152, 8.8670, 11.1675, 18.7192 | 예 | 2,092 | 8.5541 | 29.6648 |
| | swapped | 40 | 1.0152, 8.8670, 11.1675, 18.7192 | 예 | 2,092 | 8.5541 | 29.6648 |
| 삼각파 + 램프 0.1→0.9 | 둘 다 | — | — | — | — | — | — |
| 톱니파 동률 지속 | not | 2 | 0.1, 9.9 | 예 | 2,006 | 16.714 | 75.084 |
| | swapped | 2 | 없음 | 아니오(둘 다 꺼짐) | 2,006 | 4.284 | 71.740 |

- **톱니파 + 상수, 삼각파 + 램프 0.2→0.8.** 두 변형의 행 시각, 상·하측 에지, `L1_A`·`VC_V`가 비트 단위로 같다(최대 차 0).
- **삼각파 + 램프 0.1→0.9.** 두 변형 모두 `insufficientPrecision`(`Unable to certify the rectifier mode over 0.000035 to 0.0000351 s (D1, Q1)`)으로 멈춘다.
  - NOT과 무관하다. main `e28a511` CLI도 NOT이 없는 `swapped` 회로(v9 사본)에서 같은 진단으로 멈췄다.
  - 기존 커널의 저 듀티 정류 모드 인증 한계로, 이 PR 범위 밖이다.
- **톱니파 동률 지속.** 지령 기울기가 톱니파와 같아 첫 주기 동안 두 입력이 같다.
  - 기존 비교기 규칙상 동률이 계속되면 출력이 0이다. 그래서 `swapped`는 0.1–10 µs 동안 상·하측 비교기가 모두 0이고, 두 스위치가 함께 꺼진다.
  - `not`은 같은 구간에서 하측을 켠다.
  - 이후 듀티 100%에서는 두 변형의 게이트가 같다. 첫 주기의 차이가 LC 진동으로 남아 끝 값이 다르다(`L1_A` 최대 차 13.57 A, `VC_V` 16.75 V).
  - 두 비교기로 만든 상보 구동은 동률에서 상보가 깨지지만, NOT은 정의상 깨지지 않는다.

## 회귀

- **파형·추적.** 계측 빌드의 `byte_diff --trace`에서 main `e28a511`과 72/72 일치했다. 비교 항목은 파형·전환·게이트 추적·감사·작업 계수다. `traceEnabled: true`, L1 실패 0, 최대 η 3.79×10⁻¹⁶이다.
  - main 입력 목록 36개는 `version` 9→10 외에 같다. 이것은 문서 JSON을 비교해 먼저 확인했다.
  - 변경 쪽은 `--cases`로 main 목록 36개를 고르고, 각 v10 문서를 `--head-input`으로 지정했다. 기준 쪽은 main의 v9 입력이다.
  - 기존 입력에는 NOT이 없다. NOT이 든 회로는 main이 v10을 읽지 못해 위 시험과 대조로 확인했다.
- **비용.** `bench_4pt`로 4점×2적분법을 교대 측정했다. 논리 CPU 11 하나(Ryzen 5 5600X)에 고정했고, 측정 중 다른 빌드는 실행하지 않았다.
  - 결과: 8건 모두 `+5% 이내`이고, 작업 계수는 양쪽이 같다.
  - 기준 빌드는 main `e28a511`에 다음만 바꾼 로컬 커밋 `785e9e3`이다. main CLI가 v10 입력을 읽지 못하기 때문이다.
    - `FILE_VERSION` 9→10
    - 입력 파일의 `version` 필드
    - `engine_benchmarks.rs`의 회로 `version` 필드
  - 아래 수치는 감사를 끈 Release CLI의 CPU 중앙값(초, 기준→변경)이다.

| 입력 | 후진 오일러 | 사다리꼴 |
| --- | --- | --- |
| 커패시터 브리지 10 µs | 0.156 → 0.156 (0.0%) | 0.266 → 0.258 (−2.9%) |
| 경부하 PI 벅 | 1.641 → 1.656 (+1.0%) | 2.266 → 2.313 (+2.1%) |
| 140 ms PFC | 2.859 → 2.984 (+4.4%) | 2.797 → 2.859 (+2.2%) |
| 동기 벅 | 2.609 → 2.578 (−1.2%) | 2.875 → 2.813 (−2.2%) |

CPU 측정 단위는 1/64 s(15.6 ms)다. 140 ms PFC 후진 오일러의 +4.4%는 8틱에 해당한다. 측정 회로에는 NOT이 없고 작업 계수도 같다. 전체 35개 비용은 측정하지 않았다.

## 화면

Litzio `origin/master`(6a8feac)의 별도 worktree에서 격리된 loopback Host를 실행하고, `cargo xtask plugin` 산출물을 설치해 Windows Chrome 창 내용을 캡처했다.

- 다크 테마, 1440×900이다.
- 팔레트와 기호는 플러그인 영역만 남겼다.
- 진단은 Litzio 알림이 플러그인 영역 밖에 뜨므로 창 전체를 담았다.

| 캡처 | 내용 |
| --- | --- |
| [팔레트](assets/not-gate-344/palette.png) | 제어 라이브러리의 비교기 다음 **NOT 게이트** 타일 |
| [기호와 연결](assets/not-gate-344/symbol-properties.png) | apply 예제를 적용한 동기 벅의 `NOT1`. `in`은 PWM 게이트 넷, `out`은 Q2.g |
| [코어 진단](assets/not-gate-344/core-diagnostic.png) | 연속 지령의 NOT이 Q2.g를 구동하면 실행 실패 알림에 코어 진단을 그대로 표시 |

## 미검증 범위

- AND·OR·XOR 등 다른 논리 게이트, NOT 경로의 데드타임·지연은 범위 밖이다.
- 연속 신호의 NOT을 일반 블록에 넣으면 0을 지나는 시각을 찾지 않고 매 스텝 평가한다. 0을 정확히 지나는 시각의 출력은 스텝 격자에 따른다.
- 디지털 PWM 게이트의 NOT을 일반 신호 블록에 쓰는 경우는 거부한다. 원래 `gateA`·`gateB`의 기존 제한을 그대로 따른 해석이다.
- PLECS와의 파형 L3 대조는 하지 않았다. PLECS로 확인한 것은 NOT 진리값이다.
