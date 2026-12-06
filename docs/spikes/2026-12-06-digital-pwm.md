# 디지털 PWM 1단계 설계

- **범위** · 고정 주파수 대칭 PWM 한 레그에 SOC, ISR 지연, 섀도 로드, 상보 게이트와 턴온 데드타임을 넣는다.
- **대표 회로** · `synchronous_buck_converter` 전력단과 부하를 옮기고 양쪽을 동일한 이산 PI로 구동한다.
- **해석기** · 예정 사건에 기존 시간 경계와 오른쪽 극한 풀이를 사용한다. 아래 규격과 합격선은 구현 제안이다.

## 1단계 범위

PLECS 5.0.10 설치 예제(형식 4.7)의 동기 벅은 `Symmetrical PWM`과 `Blanking Time`을 쓴다. [대표 세트 7개](../reviews/plecs-demo-baseline.md#대표-회로-세트-제안)는 PI로 요약했으나 원본은 연속 PID다. 원본 보상기와 소프트스타트는 후속이다.

| 대표 예제 | 판정 |
| --- | --- |
| `synchronous_buck_converter` | 같은 전력단·부하를 두고 이산 PI로 비교한다. |
| `diode_rectifier_with_pfc` | 두 문턱의 히스테리시스와 전류에 따른 비주기 전환이 필요하다. |
| `totem_pole_bridgeless_boost_pfc_converter` | 원본 PR 전류 보상에 전달함수가 필요하다. |
| `dual_active_bridge_converter` | 결합 권선, 브리지 간 가변 위상과 원본 이산 제어가 필요하다. |
| `half_bridge_llc_converter_with_analysis_tools` | 결합 권선, 가변 주파수와 Type II 보상기가 필요하다. |
| `boost_converter`, `resonant_full_bridge_slr_converter` | 기존 고정 펄스 경로를 쓴다. |

범용 래치·히스테리시스는 입력 교차와 초기 상태 규칙이 필요해 미룬다. 다중 ISR, 듀티 의존 SOC, 톱니 모드와 가변 위상·주파수는 시계 재동기화 또는 예약 갱신이 필요한 후속 범위다.

## 사건 순서

`T = 1/f`, 주기 `n = 0, 1, …`에서 ZERO는 `n/f`(골), PRD는 `(n+0.5)/f`(꼭짓점)다. 주기당 SOC 한 번, ISR 한 번을 둔다. ISR은 SOC 명목 시각+지연에 예약한다. 수락 경계의 순서는 다음과 같다.

1. **SOC** · 직결 센서는 왼쪽 전기 해, 다른 신호는 직전 유지값을 읽는다. 만기가 같은 샘플러는 일괄 갱신한다. ISR은 자신을 예약한 SOC 표본을 사용한다.
2. **ISR 완료** · 해당 PI와 지령 경로를 의존 순서로 한 번 평가해 섀도 듀티를 쓴다. PI 간격은 첫 틱부터 `T`다.
3. **섀도 로드** · 그 시각까지 완료한 최신 값을 활성 듀티로 복사한다. 동시 완료는 즉시 적용하며 로드 이후 완료는 다음 허용 로드를 기다린다.
4. **게이트** · 로드 이후 활성 듀티 `D`로 시작하는 반주기와 에지를 결정한다. `0 < D < 1`에서 상승 반주기는 `(n+D/2)/f`에 A 요청이 내려가고, 하강 반주기는 `(n+1-D/2)/f`에 A 요청이 올라간다. `D=0`이면 A 요청은 항상 낮고, `D=1`이면 항상 높다. 경계의 오른쪽 요청을 한 번 확정하고 B 요청은 그 보수로 둔다.
5. **데드타임** · 턴오프와 무효 예약 취소를 먼저 처리한다. 새 턴온은 요청 변경+`deadTime_s`에 예약하고, 만기에도 유효할 때만 켠다. 반전과 만기가 같으면 취소한다. 지연 0에서도 OFF→ON 순서다. 최종 게이트들을 물리 전환에 함께 적용한다.

시간 0은 두 게이트 OFF의 초기 전기 해를 쓴다. 섀도·활성값은 `initialDuty`에서 시작한다. 시각 0의 예정 사건을 위 순서로 실행하며 최초 턴온에도 데드타임을 적용한다.

예를 들어 `T=4 µs`, SOC=ZERO, 로드=ZERO에서 `8 µs` SOC의 지령은 지연 0이면 `8 µs`에, 지연 100 ns면 `12 µs`에 적용한다. 로드를 `both`로 고르면 지연 100 ns의 같은 지령은 `10 µs`에 적용한다.

기존 캐리어·비교기의 근 탐색, ZOH 왼쪽 표본, `dutyPwm` 중앙 SOC의 `capture_after_latch`를 유지한다. 혼용 시 같은 경계의 물리 명령을 함께 적용한다. ISR 입력은 동일 PWM의 SOC 표본·상수와 그 연산으로 제한한다. 새 게이트·비교기 값의 즉시 참조는 진단한다.

## 해석기 연결

- [`Control::next_event`](../../crates/litzsim-core/src/solver/control.rs#L798)와 [`next_discontinuity`](../../crates/litzsim-core/src/solver.rs#L750)가 가져가는 최솟값에 예정 SOC·ISR·로드·게이트 만기를 포함한다. [`Clock::next_edge`](../../crates/litzsim-core/src/solver.rs#L1527)처럼 틱 번호로 계산하고 기존 [`same_clock_time`](../../crates/litzsim-core/src/solver.rs#L66)을 쓴다. 양수 지연이나 연속 틱이 수치 해상도에서 동률이면 소자 ID와 시각으로 진단한다.
- [수락 루프](../../crates/litzsim-core/src/solver.rs#L491)에서 [`capture_due`](../../crates/litzsim-core/src/solver/control.rs#L937)와 [`run_step`](../../crates/litzsim-core/src/solver/control.rs#L1030)의 표본·PI 평가를 재사용한다. 비교기·자연 사건이 먼저 검출되면 그 경계부터 처리한다. 탐색과 기록용 평가는 섀도·타이머·게이트의 수락 상태를 전진시키지 않는다.
- 게이트가 바뀐 경우 기존 [구동 전환과 `natural.right_limit`](../../crates/litzsim-core/src/solver.rs#L603)로 넘겨 저장 상태를 보존하고 새 모드를 검사한다. 예정 시각에는 근 탐색이나 별도의 정확 유리수 인증 경로를 추가하지 않는다. 자연 전환과 기존 비교기의 탐색·검증은 그대로 적용된다. 0.25 ps 이내 전환의 군집화는 L3 비교에만 쓴다. [소유자 결정](https://github.com/litzio/litzsim/issues/163#issuecomment-7437700496)

## 파일과 편집 계약 제안

[`FILE_VERSION`](../../crates/litzsim-core/src/circuit/mod.rs#L47)을 7→8로 올리고 등록 예제·README 규격·저장→재열기 시험을 함께 갱신한다. 이전 버전 파일 읽기 호환은 두지 않는다.

| 위치 | 필드와 의미 |
| --- | --- |
| 새 `digitalPwm` | 신호 입력 `duty`, 0/1 출력 `gateA`·`gateB`. 공통 소자 정의에서 NMOS의 `g`에 연결할 수 있게 한다. |
| `digitalPwm.parameters` | `frequency_Hz`(기본 100000, 양의 유한 주파수·주기), `socEvent`(`zero`/ `prd`, 기본 `zero`), `isrDelay_s`(기본 0, `0 ≤ 값 < T`), `shadowLoad`(`zero`/ `prd`/ `both`, 기본 `zero`), `deadTime_s`(기본 0, `0 ≤ 값 < T/2`), `initialDuty`(기본 0, 0–1). 런타임 유한 듀티는 0–1로 제한한다. 비유한 입력은 오류다. |
| 기존 `sampler`, `pi` | 각각 `soc: {"mode":"pwmSoc","pwm":"DPWM1"}`, `sampleClock: {"mode":"pwmIsr","pwm":"DPWM1"}`를 추가한다. 참조는 `digitalPwm` ID여야 한다. 해당 PI는 ISR에만 상태를 갱신한다. |

편집기 부품·속성·단자는 [코어 소자 정의](../../crates/litzsim-core/src/circuit/library.rs#L134)를 따른다. CLI `inspect --json`·`apply --schema`에 설정을 노출한다. 공통 코어가 `add`·배선·`setParameter`, 단자 방향과 이름 변경·복사·삭제의 참조 처리를 담당한다. 두 게이트는 단자별 파형으로, SOC·ISR·로드·활성 듀티는 PWM ID·틱과 함께 기록한다.

## 사전 고정 검증

- **동기 벅 모델.** 원본 파일에서 12 V, L 30 µH·직렬 1 mΩ(`Rl` 소자값), C 15 µF·ESR 7.5 mΩ, 이상 MOSFET과 바디 다이오드, 초기 0 A·0 V, 250 kHz, 데드타임 20 ns, 10 ms 종료를 취한다. 200 Hz·50% 부하 신호가 켜지면 5 Ω 두 개가 병렬이고 꺼지면 5 Ω 하나다. LitzSim에서는 `variableResistor`로 2.5/5 Ω을 선택한다. 양쪽에 5 V 지령, ZERO SOC, ISR 지연 100 ns, PRD 로드, 초기 듀티·PI 적분값 5/12, `Kp=0.08`, `Ki=80 s⁻¹`, 출력 한계 0.01–0.99를 적용한다. 기존 [PI 차분·포화 규칙](../../crates/litzsim-core/src/solver/control.rs#L1247)을 양쪽에 명시한다.
- **전력단과 폐루프.** 같은 듀티 열(5/12, 2.5 ms SOC에서 0.45 지령)로 먼저 대조하고 위 PI로 폐루프를 비교한다. PLECS 참조는 독립 타이머 모델로 위 순서를 명시한다. 제품 기준은 Auto·최대 1 ms·RelTol 1e−4, 정밀 기준은 최대 20→10 ns·RelTol 1e−7→1e−8로 조인다. 정밀 결과 간 관측량 차이는 아래 허용치의 1/5 이내여야 한다. LitzSim은 기본 적분법(사다리꼴, #299) 명목 20 ns와 10 ns에서 같은 판정선을 적용한다.
- **L3 합격선.** 7.46–7.50, 9.96–10.00 ms 각 10주기에서 `Vout`·`IL` 평균/RMS/피크와 부하 평균 전력은 1%, 주기별 피크 간 리플의 평균은 5% 이내다. 분모는 `max(|기준값|, 정격의 1%)`(5 V, 2 A, 10 W)다. 공통 10 ns 격자로 구적하고 피크·리플에는 사건 양쪽을 포함한다(구간 끝은 왼쪽 값). 7.5 ms 부하 제거 후 주기 평균 전압의 최종값 ±2% 정착시간은 5%(분모 하한 1주기), 오버슈트 차이는 5 V의 1% 이내다. 미정착은 실패이며 두 대조 모두 완주해야 한다. [L3 초기 후보](../purpose.md#정확도와-속도)
- **사건 합격선.** 같은 듀티 열에서 에지 시각 오차 ≤1 ps, 게이트 중첩 0, 데드타임 중 바디 다이오드의 도통 방향 일치를 요구한다. 폐루프는 모델이 정의한 SOC→ISR→로드→게이트 순서와 반영 주기를 비교한다. 독립 시각표로 로드 직전·동시·직후 ISR, 세 로드 설정, 0·1 듀티, 만기와 반전이 같은 짧은 펄스, 비교기와 겹친 SOC 및 마지막 경계를 검사한다. 기록 간격을 바꿔도 사건과 진단이 같아야 한다.

[기존 부스트 기준 데이터](../reviews/plecs-demo-baseline.md#부스트-시범-결과)는 검증 방법에 사용했다. 동기 벅의 기준 파형과 완주는 구현 후 확인한다. 결과는 [디지털 PWM 1단계 검증](../reviews/digital-pwm-validation.md)에 기록했다.

## 소유자 결정

1단계를 고정 주파수 대칭 PWM 한 레그와 동기 벅의 이산 PI 대조에 한정해 승인하시겠습니까?

**추천** · 이 범위로 듀티 반영 주기와 데드타임을 함께 검증한다.

**결정(2026-12-06)** · 소유자가 위 범위를 승인했다. [#163 기록](https://github.com/litzio/litzsim/issues/163)
