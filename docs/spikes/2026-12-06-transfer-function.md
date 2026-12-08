# 전달함수 1단계 설계

- **범위** · 1단계는 연속 전달함수(분모 3차 이하, 초기 상태 지정)만 넣는다. 이산 전달함수는 #337이 v8에 넣은 `pwmIsr`를 쓰는 2단계로 둔다.
- **해석기** · 시계 없는 `pi`·`integrator`와 같은 매 스텝 제어 경로에서 계산한다. 새 정확 인증 경로는 없다. 적분법은 사다리꼴이다(소유자 결정).
- **검증** · 해석해 시험 5종과 PLECS `buck_converter_with_digital_controls` 연속 구성 대조의 판정선을 아래에 고정한다.

## 1단계 범위

보상기는 PLECS 5.0.10 설치 예제 파일에서 읽었다. 대표 세트의 부스트, 브리지 PFC, SLR에는 전달함수가 없다.

| 대상 | 원본 보상기 | 1단계 이후 |
| --- | --- | --- |
| `totem_pole_bridgeless_boost_pfc_converter` | 50 kHz ZOH 오차 → `kp + ki·s/(s²+ω²)`, ω = 2π·50 | [기준선](../reviews/plecs-demo-baseline.md#부족한-부품과-제어-우선순위)의 유일한 부족 항목이 풀린다. L3 대조는 대표 세트 작업에서 한다. |
| `half_bridge_llc_converter_with_analysis_tools` | 연속 `wp0/s`, `(s/wz1+1)/(s/wp1+1)` | 보상기만 표현된다. 권선·가변 주파수 PWM이 남는다. |
| `dual_active_bridge_converter` | 이산 2차, Ts 200 µs | 2단계. 권선·위상 PWM이 남는다. |
| `synchronous_buck_converter` | 연속 PID | #337의 디지털 PWM과 함께 원본 보상기로 대조할 수 있다. |
| OBCM 토템폴 PFC의 PR | 연속 2차 | 1단계로 표현한다. |
| OBCM CLLC 보상기 | Type II/III 또는 2P2Z·3P3Z 가정 | 연속은 1단계, 이산은 2단계. 폐루프는 가변 주파수 PWM 뒤다. |

- **연속 먼저.** 새로 열리는 토템폴과 PLECS 대조 예제가 연속이다. 이산형은 여는 대표 회로가 없고 시계가 #337의 v8 규칙에 걸린다.
- **차수·계수.** `numerator`, `denominator`는 s 내림차순 숫자 배열이다(PLECS와 같다). 분모 차수 `n`은 1–3, 분자 차수는 `n` 이하다(직접 전달 허용). 값은 유한하고 분모 최고차항은 0이 아니어야 하며 코어가 정규화한다. PR은 2차, Type III는 3차이고 더 높은 차수는 직렬로 잇는다. `n = 0`은 `gain`을 쓰라고 진단한다.
- **초기 상태.** `initialState`는 아래 정준형 `x`의 길이 `n` 배열이고 생략하면 0이다. PLECS `X0`의 상태 순서는 확인하지 않았다(대조 예제는 모두 0).
- **포화·와인드업.** 블록에 두지 않는다. PLECS 전달함수에도 없고 원본은 별도 포화 블록을 쓰므로 기존 `limiter`를 뒤에 둔다. 정준형 상태의 클램프는 후속이다.

## 수치 방법

정규화한 `H(s) = d + (c₍ₙ₋₁₎sⁿ⁻¹ + … + c₀)/(sⁿ + a₍ₙ₋₁₎sⁿ⁻¹ + … + a₀)`를 가제어 정준형 `x₁' = x₂, …, xₙ' = u − Σaᵢxᵢ₊₁`, `y = Σcᵢxᵢ₊₁ + d·u`로 실현한다. `ki/s`는 `x' = u`, `y = ki·x`이므로 `pi`의 초기 적분 `I₀`는 `initialState = [I₀/ki]`다.

- **결합.** [아날로그 제어 §3](2026-11-30-analog-control.md#3-전력과-제어의-결합-순서)대로 수락 스텝 끝 `tₖ`에서 의존 순서로 평가하고, 센서는 왼쪽 전기 해를 읽는다. `h`는 방금 끝난 실제 스텝 길이(분할 포함)이고 시각 0은 `h = 0`, `y₀ = C·x₀ + d·u₀`다. 출력은 다음 구간에만 쓰이며 전력단 행렬에 들어가지 않는다.
- **적분.** 사다리꼴은 `(I − hA/2)xₖ = (I + hA/2)xₖ₋₁ + (h/2)B(uₖ₋₁ + uₖ)`이며 `uₖ₋₁`은 직전 평가의 입력(샘플러 갱신 뒤 값)이다. 후진 직사각형은 `(I − hA)xₖ = xₖ₋₁ + hB·uₖ`로 현 `integrator`·`pi`와 같다. `n ≤ 3`이므로 매 평가에서 부분 피벗 소거로 푼다.
- **사건.** 오른쪽 해로 재평가하지 않는다. 센서 값이 사건에서 도약하면 다음 스텝의 `uₖ₋₁`은 왼쪽 값이고 국소 오차는 `h·Δu/2`다. 비교기 근 탐색의 시험 평가 뒤에는 `x`, `uₖ₋₁`을 되돌린다. 래치 뒤 `Late` 평가는 건너뛴다.
- **시계.** `sampleClock`을 받지도 상속하지도 않는다. PLECS처럼 ZOH 뒤에서도 연속 상태다(토템폴의 50 kHz ZOH → PR). 하류로 시계를 전파하지 않아 하류 `pi`가 샘플러 시계를 상속하지 않는다. 대수 루프 판정에서는 즉시 입력으로 센다.

**2단계 이산 규칙(미리 고정).** `discreteTransferFunction`은 z 내림차순 계수(PLECS와 같다), 3차 이하, 직접형 II 전치, 같은 `initialState` 규칙을 쓴다. 시계는 `pi`처럼 `sampleClock`(`fixed`·`pwm`·v8 `pwmIsr`) 또는 상속이며 없으면 오류다. 틱마다 한 번 계산하고 `pwmIsr`면 ISR 순서에서 PI 자리에 둔다. 계수에 Ts가 들어 있어 다시 이산화하지 않는다.

## 해석기 연결

- [`Equation`](../../crates/litzsim-core/src/solver/control.rs#L11)에 정규화 계수·`x`·`uₖ₋₁` 항을 추가하고 [`from_part`](../../crates/litzsim-core/src/solver/control.rs#L67)에서 검증한다. [`evaluate`의 `Integrator`·`Pi` 갱신](../../crates/litzsim-core/src/solver/control.rs#L1395) 옆에서 같은 `interval`로 갱신한다.
- [`reset_trial`](../../crates/litzsim-core/src/solver/control.rs#L1546)이 상태를 되돌리고 [`retain_observations`](../../crates/litzsim-core/src/solver/control.rs#L1229)는 연속 적분기와 같게 다룬다. [`resolve_timing`](../../crates/litzsim-core/src/solver/control.rs#L1730)에서 시계를 끊고 [`supports_sample_clock`](../../crates/litzsim-core/src/circuit/mod.rs#L487)에는 넣지 않는다.
- 예정 사건이 없어 [`next_discontinuity`](../../crates/litzsim-core/src/solver.rs#L769)와 [수락 루프](../../crates/litzsim-core/src/solver.rs#L530)는 바꾸지 않는다.

## 파일과 편집 계약 제안

#337의 v8 다음으로 [`FILE_VERSION`](../../crates/litzsim-core/src/circuit/mod.rs#L68)을 8→9로 올린다. 이전 버전 읽기는 두지 않고 등록 예제·README 규격·저장→재열기 시험을 함께 갱신한다.

| 위치 | 내용 |
| --- | --- |
| 새 `transferFunction` | 신호 `in`·`out`, 기호 `TF`, 제어 라이브러리. 기본값 `numerator: [1]`, `denominator: [1e-4, 1]`. |
| 형식 | 첫 숫자 배열 파라미터다. [코어 소자 정의](../../crates/litzsim-core/src/circuit/library.rs#L104)가 검증하고 `apply --schema`·`inspect --json`에 배열로 노출한다. |
| 편집 | `setParameter`로 배열을 바꾼다. 분모 차수가 바뀌어 길이가 틀린 `initialState`는 공통 코어가 같은 연산에서 지우고 알린다. 화면과 CLI가 같은 연산을 쓴다. |
| 화면·기록 | 속성 칸은 공백·쉼표 구분 계수를 받고 코어 진단을 표시한다. 출력은 `<ID>_out`이다. |

## 사전 고정 검증

**해석해(`cargo test`).** 판정선은 선행 오차항(사다리꼴 `(ph)²/12`, 후진 `ph/2`) 추정치의 약 3배이며, 추정치는 독립 계산(NumPy)으로 확인했다.

| 시험 | 조건 | 지표 | 사다리꼴 / 후진 |
| --- | --- | --- | --- |
| 1차 지연 | `1/(τs+1)`, τ = 100 µs, 계단, h = 1 µs, 1 ms | 최대 오차. h 절반 오차비 | 1e−5 / 5e−3. 3.5–4.5 / 1.8–2.2 |
| PR 정현 | `s/(s²+ω²)`, ω = 2π·50, `sin ωt`, h = 1 µs, 0.2 s | `(t/2)·sin ωt` 대비 마지막 20 ms 최대 오차/최대값 | 1e−6 / 1.5e−2 |
| 리드, 분할 스텝 | `(s/ωz+1)/(s/ωp+1)`, ωz = 2π·1.7 kHz, ωp = 2π·14.5 kHz, 계단, 50 ns 격자 + 100 kHz 에지(위상 4.123 µs), 200 µs | `y(0) = ωp/ωz`(상대 1e−12), `1 + (ωp/ωz − 1)e^(−ωp·t)` 대비 최대 오차 | 1.5e−5 / 2e−2 |
| 3차 | 극 2π·{1, 20, 50} kHz, DC 이득 1, 계단, h = 10 ns, 1 ms | 유수 해석해 대비 최대 오차 | 1e−8 / 5e−5 |
| 초기 상태·PI | `ki/s`, `initialState = [x₀]`, 입력 0. 상수 오차 1000 스텝의 `kp + ki/s`와 비포화 `pi` | `y = ki·x₀` 유지. 상대 차 | 1e−12 (공통) |

대조 회로는 기록 간격 1 µs와 전체 기록에서 사건 시각·진단이 같아야 하고, 전달함수 없는 등록 예제는 파형 바이트가 같아야 한다.

**PLECS 대조.** `buck_converter_with_digital_controls`는 전달함수만 부족하다([기준선 표](../reviews/plecs-demo-baseline.md#설치-예제-분류)). 임시 사본에서 보상기를 연속 구성으로 고른다(원본 선택값 2).

- **모델.** 28 V, L 50 µH(0 A), C 500 µF(0 V), 3 Ω, 이상 MOSFET·다이오드, 0–1 삼각파 100 kHz 비교, 5 ms. 제어는 `15 − Vout` → 이득 0.3 → 위 리드이고, 그 출력과 `Ki = 2π·500` → 적분기(초기 0.1)의 합을 0.1–0.9로 포화한다. 적분기 한계는 ±1e9(원본 무한), 비교 방향은 원본을 따른다.
- **설정.** PLECS 제품 기준은 원본 DOPRI·RelTol 1e−6·최대 1 ms, 정밀 기준은 RelTol 1e−8·최대 10 ns이며 둘의 차는 허용치의 1/5 이내여야 한다. LitzSim은 사다리꼴(#299) 명목 20 ns와 10 ns에 같은 판정선을 쓴다.
- **L3 합격선.** 4.9–5.0 ms 10주기의 `Vout`·`IL` 평균/RMS/피크 1%, 주기별 피크 간 리플 평균 5%(분모 `max(|기준값|, 정격의 1%)`, 15 V·5 A). 0–5 ms 주기 평균 변조지수 최대 차 0.01, 기동 `Vout` 최대값 차 15 V의 1%. 공통 10 ns 격자로 구적하고 사건 양쪽을 포함한다. 둘 다 완주해야 한다.
- **실행.** PLECS 기준은 구현 뒤 [시범 스크립트](../../tools/verify/plecs/run_demo_baseline.py) 방식으로 만든다(이번에는 실행하지 않음). 스텝 수와 Release CPU는 기록만 한다.

## 소유자 결정

연속 전달함수의 매 스텝 적분을 회로 기본값과 같은 사다리꼴로 하시겠습니까, 기존 `integrator`·`pi`와 같은 후진 직사각형으로 하시겠습니까?

**추천** · 사다리꼴. 독립 계산에서 PR 정현(h = 1 µs, 0.2 s) 오차는 후진 4.8e−3, 사다리꼴 2.6e−7, 1차 지연은 1.8e−3 대 3.1e−6이었다. 후진의 수치 감쇠가 PR 공진 이득을 깎는다. 비용은 직전 입력 저장 하나다. 대가로 시변 입력에서 `kp + ki/s` 전달함수와 `pi`가 O(h)만큼 다르며, 통일은 별도 결정이다.

**결정(2026-12-06)** · 소유자가 사다리꼴을 승인했다. [#163 기록](https://github.com/litzio/litzsim/issues/163)
