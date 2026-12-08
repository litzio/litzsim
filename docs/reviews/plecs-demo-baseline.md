# PLECS 예제 기반 대표 회로 조사

[#232](https://github.com/litzio/litzsim/issues/232) · PLECS 5.0 Standalone · LitzSim main `48c79c7250a9ecf0d22262cc422084a10875b2b9`.

## 시범 비교의 사전 기준

`boost_converter`의 10 V 입력, 100 µH, 200 µF, 4 Ω, 초기 0 A·0 V, 5 kHz·30% 펄스(지연 0)를 양쪽에서 사용한다. 도통 저항과 순방향 강하는 0이다. PLECS의 기존 MOSFET은 이상 바디 다이오드를 포함하는 MOSFET으로 바꿔 LitzSim NMOS와 맞춘다. 원본 Scope는 출력 전압의 RPC Outport로 바꾸고 전류계 배선은 유지한다. LitzSim은 직렬 전류계의 이상 단락을 도선으로, 병렬 전압계를 이상 전압계로 옮긴다. 제어 지령은 일정하므로 양쪽의 게이트 에지는 각 주기의 시작과 60 µs이다. 기록 및 측정을 위해 종료 시각을 원본의 10 ms에서 100 ms로 늘리고, 공통 기록 간격을 1 µs로 둔다.

- PLECS 가변은 DOPRI, 원본 최대 스텝 1 ms, 상대 허용오차 10⁻³, 초기 스텝과 절대 허용오차 자동, Refine 1을 사용한다. PLECS 고정은 Discrete, LitzSim은 BE와 사다리꼴에서 명목 해석 간격 1 µs를 사용하고 에지에서 스텝을 나눈다. LitzSim 감사는 끈다. 초기조건은 모델에서 읽는다.
- 출력 평균은 마지막 열 PWM 주기(98–100 ms)의 공통 격자에서 사다리꼴 구적, 리플은 같은 구간의 표본 최대−최소다. DOPRI 대비 평균 상대 오차 ≤1%, 리플 상대 오차 ≤5%를 시범 판정선으로 둔다. 고정 스텝이 PWM 주기의 0.5%를 차지하는 조건에서 DC 레벨과 스위칭 리플을 따로 점검하는 기준이다. 입력이 DC인 이 회로에는 교류 입력 전류 RMSE와 역률을 적용하지 않는다.
- 네 방법을 한 번씩 번갈아 실행하는 세 라운드의 프로세스 CPU 시간(사용자+커널) 중앙값을 비교한다. 각 라운드에서 PLECS DOPRI → LitzSim BE → PLECS Discrete → LitzSim 사다리꼴 순서를 유지한다. PLECS는 모델을 한 번 연 뒤 RPC 호출 전후의 서버 프로세스 CPU 차이를, LitzSim은 Release 실행 파일의 시작부터 파형 쓰기와 종료까지 CPU를 집계한다. 정확도 판정선을 통과한 경우에만 속도를 같은 정확도 범위에서 해석한다. 이 시범의 속도 합격선은 두지 않는다.

## 부스트 시범 결과

2026-12-03 17:05 KST · Windows x64 · Ryzen 5 5600X · Rust 1.100.0 GNU Release. PLECS는 설치된 5.0 Standalone에서 파일 형식 4.7 예제 `boost_converter`의 임시 사본을 실행했다. 3회 모두 같은 방법 내 평균·리플이 일치했다. 괄호는 교대 실행 순서 그대로의 CPU 표본이다.

| 방법 | 출력 평균 (V) | 리플 (Vpp) | DOPRI 대비 평균 / 리플 오차 (%) | CPU 중앙값 (s) 및 표본 | 사전 기준 |
| --- | ---: | ---: | ---: | --- | --- |
| PLECS DOPRI | 14.172332 | 1.202345 | 기준 | 0.406 (0.328, 0.484, 0.406) | 기준 |
| LitzSim BE | 14.168618 | 1.201469 | −0.02621 / −0.07284 | 0.094 (0.094, 0.141, 0.094) | 통과 |
| PLECS Discrete | 14.172332 | 1.202345 | −1.0×10⁻¹² / −1.8×10⁻¹⁰ | 0.172 (0.172, 0.281, 0.156) | 통과 |
| LitzSim 사다리꼴 | 14.172351 | 1.202344 | +0.00013482 / −0.00005257 | 0.703 (0.703, 1.031, 0.672) | 통과 |

이 조건의 BE는 DOPRI CPU 중앙값의 23%, 사다리꼴은 173%였다. BE와 사다리꼴은 [비교 실행기](../../tools/verify/plecs/demo_runner.rs)에서 같은 공통 코어의 적분법만 선택했다. 일반 Release CLI의 BE 파형 파일도 비교 실행기의 BE와 SHA-256이 일치했다. PLECS의 CPU 값은 시뮬레이션과 출력 직렬화·서버 작업을 포함한다. LitzSim은 회로 열기, 해석, 파형 파일 쓰기를 포함한다. 공유 PC에서 Windows CPU 표본은 15.625 ms 단위였고 PLECS 서버의 다른 작업량은 별도로 분리하지 않았다.

시범 결과의 판정 범위는 부스트 한 운전점의 출력 평균·표본 리플이다. 스텝 수렴, 과도구간 파형 오차, 전환 시각, 원본 예제와 이상화본 사이의 차이, PFC 입력 전류 RMSE·역률, 다른 후보의 완주 여부는 측정하지 않았다.

### 재현

저장소 루트에서 Python 3와 NumPy 2.x를 사용한다. `PLECS_DEMOS`에 설치본의 `demos` 폴더를 지정하고 PLECS Standalone의 RPC 포트 1080을 활성화한다. GNU 링커가 PATH에 있어야 한다. 스크립트는 예제를 찾아 임시 폴더에 사본을 만들고, 데모 서명을 제거한 뒤 고유한 이름으로 로드한다. PLECS 모델을 닫은 뒤 임시 폴더를 지운다. 비교 실행기와 출력 파형·요약은 `--work` 아래에 둔다. [PLECS RPC 및 해석 설정](https://docs.plexim.com/plecs/5.0/scripting/) · [시범 스크립트](../../tools/verify/plecs/run_demo_baseline.py) · [시범 회로](../../tests/fixtures/demo-boost.litzsim)

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
$plecsPid = Get-NetTCPConnection -LocalPort 1080 -State Listen |
    Select-Object -ExpandProperty OwningProcess -Unique
python -B tools/verify/plecs/run_demo_baseline.py --demos $env:PLECS_DEMOS `
    --plecs-pid $plecsPid --work target/plecs-demo-run
```

## 대표 회로 세트 제안

| 예제 | 제안 이유 |
| --- | --- |
| `totem_pole_bridgeless_boost_pfc_converter` | 제품 첫 시스템의 단상 토템폴을 외부 기준으로 둔다. 영교차와 입력 전류 추종, 역률, DC 링크를 확인한다. 원본 PR 제어를 옮기려면 전달함수가 필요하다. |
| `diode_rectifier_with_pfc` | 브리지+부스트를 대조군으로 둔다. 450 V 고정 DC 부하에서 선로 전류와 역률을 비교한다. 원본 제어 옵션을 옮기려면 릴레이와 상태 갱신이 필요하다. [Plexim 예제](https://docs.plexim.com/plecs-demos/power-supplies/diode-rectifier-with-pfc/) |
| `boost_converter` | 전력단과 펄스 제어가 작아 기동·승압·리플과 해석 비용을 재현하기 쉽다. 이번 시범 결과를 바로 사용할 수 있다. |
| `synchronous_buck_converter` | 상보 스위칭과 데드타임이 있는 강압을 보완한다. 부하 변동에서 바디 다이오드 도통과 전압 제어를 확인하려면 원본 게이트 시퀀스가 필요하다. |
| `dual_active_bridge_converter` | 두 능동 브리지의 위상차·권선 극성·누설 인덕턴스와 전력 방향을 검증한다. 절연 양방향 DC-DC 단계를 여는 기준으로 삼는다. |
| `half_bridge_llc_converter_with_analysis_tools` | 자화·누설 인덕턴스와 가변 주파수 폐루프가 공진 전류와 이득에 미치는 영향을 본다. CLLLC의 양방향 동작은 DAB와 이 회로에서 각각 필요한 기능을 확인한 뒤 별도로 검증한다. |
| `resonant_full_bridge_slr_converter` | 변압기 없이 공진 탱크와 정류 도통을 비교할 수 있다. 프리차지 링크와 스위치 양단 커패시터를 살려 영전압 턴오프의 후보로 둔다. [Plexim 예제](https://docs.plexim.com/plecs-demos/basic-topologies/resonant-full-bridge-slr-converter/) |

위 일곱 개는 소유자 검토용 제안이다. 자체 소형 회로는 구조 불변량 회귀에 계속 사용한다. [대표 회로 조사 승인](https://github.com/litzio/litzsim/issues/163#issuecomment-7371649576)

### 현재 PFC 교체 판단

`examples/pfc.litzsim`은 현 단계에서 유지하고, Plexim의 토템폴은 별도 외부 후보로 추가하는 것을 제안한다. 현재 회로는 400 µH 인덕터 두 개와 62.5 kHz·180° 위상차의 고주파 MOSFET 레그 두 개, 능동 저주파 MOSFET 레그 한 개를 쓴다. 입력 240 V RMS·50 Hz, DC 링크 지령 400 V, 40 ms 부하 계단에서 상별 PI와 입력 전압 전향 보상을 실행한다.

PLECS 예제는 입력 220 V RMS·50 Hz, 단일 부스트 인덕터, 100 kHz MOSFET 레그 한 개, 저주파 다이오드 레그를 사용한다. 전압 PI가 전류 지령을 만들고 PR 전류 보상기, 대칭 PWM 및 샘플·홀드가 고주파 레그를 구동한다. 이상 전력단은 현행 부품으로 표현할 수 있다. PR 전달함수와 원본 PWM의 샘플·게이트 처리까지 맞춰 교차 검증한 뒤 외부 기준으로 채택할 수 있다. 기존 회로는 두 상의 추종과 저주파 능동 레그 인계를 계속 검사한다. 안정화 이후 PFC 속도 1단계 목표는 기존 140 ms 조건에서 같은 정확도로 PLECS DOPRI보다 빠른 것이다. 그 측정 조건의 변경은 세트 확정 시 별도로 결정한다. [PLECS 기준선 결정](https://github.com/litzio/litzsim/issues/163#issuecomment-7370282063) · [PFC 속도 목표](https://github.com/litzio/litzsim/issues/163#issuecomment-7371151279) · [Plexim 토템폴 예제](https://docs.plexim.com/plecs-demos/power-supplies/totem-pole-bridgeless-boost-pfc-converter/)

### 부족한 부품과 제어 우선순위

후보 표의 각 부족 항목을 한 예제당 한 번 집계했다. 예를 들어 순차 게이트는 25개에 필요하며, 그중 순차 게이트가 유일한 표의 부족 항목인 예제는 8개다. 여러 항목이 있는 회로는 해당 항목을 함께 충족해야 한다. 이 수는 모델 표현 검토이며 구현 뒤 완주를 보장하지 않는다.

| 우선순위 | 필요한 부품·기능 | 필요한 후보 수 | 제안 세트에 미치는 영향 |
| ---: | --- | ---: | --- |
| 1 | 순차 게이트(래치·히스테리시스, 엣지 지연·데드타임, 가변 위상·주파수 PWM) | 25 | 브리지 PFC와 동기 벅을 열고 DAB·LLC에도 필요하다. 세부 기능은 회로마다 다르다. |
| 2 | 초기 상태를 명시할 수 있는 연속·이산 전달함수(PR·Type II/III·이산 보상기) | 18 | 토템폴의 원본 제어를 열고 DAB·LLC 닫힌 루프 대조에 필요하다. |
| 3 | 권선(변압기 비·극성·자화·누설과 두 권선 결합) | 14 | DAB·LLC 절연 전력단을 여는 선행 부품이다. 통합 자기 예제의 포화·다권선 효과는 후속이다. |
| 4 | 위상을 지정할 수 있는 다상 전원 | 13 | 선로 전환의 3상 다이오드 브리지에 먼저 적용할 수 있다. |
| 5 | 계통 제어(PLL, 좌표변환, 공간벡터·계통 변조) | 13 | 3상 계통 연계 사례에 주로 필요하다. |
| 6–9 | 독립·제어 전류원 / SCR / PV·MPPT / LED 부하 | 8 / 4 / 3 / 1 | 후속 후보의 원본 동작을 보존한다. |

## 설치 예제 분류

설치된 파일 본문과 하위 회로·라이브러리 참조, 초기화 식, 마스크 기본값을 대조했다. 아래 스위칭 주파수는 기본 운전점 또는 표시된 구성의 전력단 기준이며, 캐리어와 제어 주기가 다르면 따로 표시했다. 해석 설정은 원본의 `Solver`와 `MaxStep`이다. 후보 64개에서 선택된 해석기는 모두 가변 스텝이다. `Auto`와 `ode45`는 파일에 기록된 값을 표시한다. 원본의 `FixedStep` 필드는 고정 스텝 선택 시 사용된다.

표의 **그대로**는 전력단과 제어를 현행 부품으로 대응시킬 수 있다는 뜻이다. **단순화**는 이상 스위치로의 치환 또는 시간영역 비교에 필요한 계기만 남기는 방식이다. **부족**은 기준으로 삼으려는 전력단이나 제어를 구성하는 데 필요한 부품·기능이 빠져 있다는 뜻이다. 표는 [현행 부품 정의](../../crates/litzsim-core/src/circuit/library.rs)를 기준으로 작성했다.

후보 64개, 제외 28개를 분류했다.

| 예제 이름 | 토폴로지 | 스위칭 (kHz) | 해석 설정 | 쓰는 부품 | LitzSim 표현 | 부족한 부품·기능 |
| --- | --- | --- | --- | --- | --- | --- |
| `boost_converter` | 비동기 승압 | 5 | 가변 DOPRI · 1 ms | DC, L/C/R, MOSFET, D, 펄스 | 단순화 | — |
| `boost_converter_with_pfc_and_thermal_model` | 브리지 승압 PFC | 62.5 | 가변 RADAU · 1 ms | AC, D, MOSFET, 결합 L, L/C/R, PWM, 열망 | 부족 | 권선, 전달함수 |
| `bridgeless_boost_pfc_converter` | 듀얼 부스트 브리지리스 PFC | 100 | 가변 DOPRI · 1 ms | AC, D, IGBT, L/C/R, PR·PI, 대칭 PWM, ZOH | 부족 | 전달함수 |
| `buck_boost_converters` | 반전형·비반전형 벅부스트 | 5 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, 펄스 | 단순화 | — |
| `buck_converter_bcm` | 경계 전도 벅 | 가변(전류 영점) | 가변 Auto · 1 ms | 전압원, MOSFET, D, L/C/R, FSM, 엣지·펄스 지연 | 부족 | 순차 게이트 |
| `buck_converter_with_analysis_tools` | 고정 듀티 비동기 벅 | 100 | 가변 DOPRI · 1 ms | DC, NMOS, D, L/C/R, 삼각파·비교기, 신호 주입 | 단순화 | — (시간영역) |
| `buck_converter_with_cascaded_controls` | 전압·피크 전류 제어 벅 | 100 | 가변 DOPRI · 1 ms | DC, NMOS, D, L/C/R, 피크 전류 PWM, PI, FSM | 부족 | 순차 게이트 |
| `buck_converter_with_digital_controls` | 아날로그·디지털 제어 벅 | 100 | 가변 DOPRI · 1 ms | DC, NMOS, D, L/C/R, 전달함수·이산 전달함수, PWM | 부족 | 전달함수 |
| `buck_converter_with_loop_gain_analysis` | 폐루프 벅 | 100 | 가변 DOPRI · 1 ms | DC, NMOS, D, L/C/R, PI, PWM, 루프 이득 계기 | 단순화 | — (소신호 기능 제외) |
| `buck_converter_with_parameter_sweep` | 고정 듀티 벅·파라미터 스윕 | 100 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, PWM, Op-Amp | 단순화 | — (고정 운전점) |
| `buck_converter_with_peak_current_control` | 피크 전류 모드 벅 | 50 | 가변 DOPRI · 1000 ms | DC, MOSFET, D, L/C/R, 피크 검출, 연속·이산 PI | 부족 | 순차 게이트, 전달함수(이산 선택) |
| `buck_converter_with_stray_igbt_tail_current` | IGBT 비동기 벅 | 1 | 가변 RADAU · 1 ms | DC, L/R, IGBT 꼬리전류 모델, 역회복 D | 단순화 | — (꼬리전류·역회복 목적 제외) |
| `buck_converter_with_thermal_model` | 전기·열 연계 IGBT 벅 | 25 | 가변 DOPRI · 1 ms | DC, IGBT, D, L/C/R, 펄스, 히트싱크·열망 | 단순화 | — (전기 파형 한정) |
| `buck_converter_with_voltage_controls` | 전압 피드백 벅 | 100 | 가변 DOPRI · 1 ms | DC, NMOS, D, L/C/R, PWM, Op-Amp, 연속·이산 전달함수 | 부족 | 전달함수 |
| `cascaded_multilevel_inverter` | 직렬 H-브리지 다레벨 인버터 | 10 | 가변 DOPRI · 1 ms | DC, H-브리지, L/R, 위상 이동 PWM, 블랭킹 | 부족 | 순차 게이트 |
| `cuk_converter` | 반전 Ćuk | 5 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, 펄스 | 단순화 | — |
| `cuk_converter_with_integrated_magnetics` | 통합 자기 Ćuk | 500 | 가변 DOPRI · 1 ms | DC, NMOS, D, C/R, 자기 인터페이스·포화·누설, 펄스 | 부족 | 권선 |
| `cycloconverter` | 3상 사이클로컨버터 | 선로 전환(50 Hz 입력, 10 Hz 출력) | 가변 RADAU · 1 ms | 3상 전압원, SCR 브리지, Yy 변압기, PLL, 6펄스 점호 | 부족 | SCR, 권선, 계통 제어, 다상 전원 |
| `diode_rectifier` | 단상 브리지 정류기 | 선로 전환 | 가변 DOPRI · 1 ms | AC, D, L/C/R | 그대로 | — |
| `diode_rectifier_with_pfc` | 단상 브리지+승압 PFC | 가변(히스테리시스 계열) | 가변 RADAU · 1 ms | AC, DC 부하원, D, IGBT, L/C/R, 릴레이·메모리, 포화 | 부족 | 순차 게이트 |
| `dual_active_bridge_converter` | 절연 DAB, 위상천이 | 250 | 가변 DOPRI · 1 ms | DC, MOSFET/D 두 풀브리지, L/C/R, 변압기·자기망, 위상 PWM, 이산 제어, 열망 | 부족 | 권선, 순차 게이트, 전달함수 |
| `flyback_converter` | 개루프 플라이백 | 1000 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, 변압기, 펄스 | 부족 | 권선 |
| `flyback_converter_with_analog_controls` | 아날로그 전압 제어 플라이백 | 20 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, 변압기, PI, 대칭 PWM | 부족 | 권선 |
| `flyback_converter_with_magnetics` | 피크 전류 제어 자기 플라이백 | 20 | 가변 DOPRI · 1 ms | DC, NMOS, D, L/C/R, 포화·누설 자기망, 이산 PID, 피크 PWM | 부족 | 권선, 순차 게이트, 전달함수 |
| `flying_capacitor_dcdc_converter` | 플라잉 커패시터 다레벨 DC-DC | 20(캐리어) | 가변 RADAU · 1 ms | DC, FC 하프브리지, L/C/R, 위상 변조, 턴온 지연 | 부족 | 순차 게이트 |
| `flying_capacitor_single_phase_inverter` | 단상 플라잉 커패시터 인버터 | 10(캐리어) | 가변 RADAU · 1 ms | DC, FC 하프브리지, L/C/R, 사인 기준, 턴온 지연 | 부족 | 순차 게이트 |
| `forward_converter` | 단일 스위치 포워드 | 5 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, 변압기, 펄스 | 부족 | 권선 |
| `h_bridge_inverter_circuit` | 단상 H-브리지 | 0.05 | 가변 ode45 · 1 ms | 전압원, 이상 신호 스위치, L/R, 펄스·조합 논리 | 단순화 | — (상보 고정 펄스로 치환) |
| `half_bridge_llc_converter_with_analysis_tools` | 폐루프 하프브리지 LLC | 가변(100 kHz/V 변조 이득) | 가변 RADAU · 1 ms | DC, NMOS, D, L/C/R, 변압기, 가변 주파수 PWM·지연, Type II | 부족 | 권선, 순차 게이트, 전달함수 |
| `inverter_with_cscript_based_modulator` | 단상 H-브리지 바이폴라 PWM | 20 | 가변 RADAU · 1 ms | DC, 브리지, R/L, C-Script 변조, 사인 기준 | 단순화 | — (고정 주파수 비교기로 재작성) |
| `llc_variable_frequency_resonant_converter` | 풀브리지 LLC·소프트스타트 | 가변(50 kHz 변조기 기준) | 가변 Auto · 1 ms | DC, MOSFET, D, L/C/R, 자기 인터페이스, C-Script, 가변 PWM·지연, 열망 | 부족 | 권선, 순차 게이트 |
| `microgrid_in_island_operation` | 독립 마이크로그리드 다중 인버터 | 2(인버터 마스크) | 가변 RADAU · 20 ms | DC, 다수 인버터, L/C/R, 좌표변환, 전력·주파수 제어 | 부족 | 계통 제어 |
| `multi_phase_current_source_inverter` | 다상 전류원 인버터 | 50 | 가변 Auto · 1 ms | DC 전류원, NMOS/D, L/C/R, PWM, 조합 논리 | 부족 | 전류원, 순차 게이트 |
| `multiphase_synchronous_buck_converter` | 인터리브드 동기 벅 | 1000(상별) | 가변 DOPRI · 1 ms | DC, NMOS, L/C/R, 이산 PID, 주기 평균·블랭킹, 다중 PWM | 부족 | 순차 게이트, 전달함수 |
| `npc_converter` | 3상 3레벨 NPC | 16 | 가변 DOPRI · 1 ms | AC, 전류원, NPC 모듈, L/C/R, PLL·dq PI, 3레벨 PWM | 부족 | 전류원, 순차 게이트, 계통 제어, 다상 전원 |
| `phase_shift_dcdc_converter_with_integrated_magnetics` | 위상천이 풀브리지 절연 DC-DC | 20 | 가변 RADAU · 1 ms | DC, NMOS/D, L/C/R, 통합 자기망, 위상 PWM, 열망 | 부족 | 권선, 순차 게이트 |
| `resonant_full_bridge_slr_converter` | 풀브리지 직렬 공진(SLR) | 8 | 가변 RADAU · 0.002 ms | 프리차지 DC 링크, IGBT/D, L/C/R, 펄스 | 단순화 | — (IGBT→이상 MOSFET+직렬 D) |
| `resonant_half_bridge_slr_converter` | 하프브리지 직렬 공진(SLR) | 2 / 3(구성별) | 가변 DOPRI · 1 ms | DC, IGBT/D, L/C/R, 펄스 | 단순화 | — (IGBT→이상 MOSFET+직렬 D) |
| `series_capacitor_buck_converter` | 직렬 커패시터 인터리브드 벅 | 가변(고정 온타임, 설계 2000) | 가변 DOPRI · 1 ms | DC, NMOS, L/C/R, 펄스 지연·플립플롭 | 부족 | 순차 게이트 |
| `single_ended_primary_inductance_converter` | SEPIC | 10 | 가변 DOPRI · 1 ms | DC, MOSFET, D, L/C/R, PWM·평균 | 단순화 | — (평균은 후처리) |
| `single_phase_active_filter` | 단상 병렬 능동 필터 | 가변(히스테리시스), 계통 50 Hz | 가변 DOPRI · 1 ms | AC/DC, IGBT/D, L/C/R, PLL·릴레이, 푸리에 계기 | 부족 | 순차 게이트, 계통 제어 |
| `single_phase_battery_charger` | 단상 PFC+절연 충전기 | 100(PFC), 20(DC-DC) | 가변 RADAU · 1 ms | AC, NMOS/D, L/C/R, 결합 L·자기망, 이산 PID, 위상 PWM, 열망 | 부족 | 권선, 순차 게이트, 전달함수 |
| `single_phase_pv_inverter` | 단상 계통 연계 PV 인버터 | 25(캐리어 12.5) | 가변 DOPRI · 1000 ms | AC, 전류원·PV 룩업, IGBT/D, L/C/R, C-Script MPPT, PR, PWM | 부족 | 전류원, 전달함수, PV 제어 |
| `single_phase_pv_inverter_with_partial_shading` | 부분 음영 PV, 부스트+단상 인버터 | 20 / 20 | 가변 RADAU · 1 ms | AC, PV·전류원, IGBT/D, L/C/R, C-Script·FSM MPPT, 이산 제어 | 부족 | 전류원, 전달함수, PV 제어 |
| `space_vector_control_of_a_boost_system` | 3상 PWM 승압 정류기 | 25 | 가변 RADAU · 1000 ms | 3상 전압원, 전류원, IGBT/D, L/C, PLL·공간벡터 PWM | 부족 | 전류원, 순차 게이트, 계통 제어, 다상 전원 |
| `statcom_cascaded_h_bridge_converter` | 직렬 H-브리지 STATCOM | 0.3(캐리어) | 가변 RADAU · 1 ms | 3상 AC, H-브리지, L/C/R, PLL·좌표변환·PI | 부족 | 계통 제어, 다상 전원 |
| `swiss_rectifier_with_digital_controller` | 3상 Swiss 정류기 | 28 | 가변 RADAU · 10 ms | 3상 AC, IGBT/D, L/C/R, 디지털 PID·PWM·섹터 선택 | 부족 | 순차 게이트, 전달함수, 다상 전원 |
| `synchronous_buck_converter` | 동기 벅: 피드백과 데드타임 | 250(전력단) | 가변 Auto · 1 ms | DC, NMOS, L/C/R, PI, PWM·래치·블랭킹 | 부족 | 순차 게이트 |
| `three_level_boost_pfc_converter` | 단상 3레벨 승압 PFC | 100 | 가변 DOPRI · 1 ms | AC, NMOS/D, 분할 C, L/R, PR·PI, 대칭 PWM | 부족 | 전달함수 |
| `three_phase_diode_bridge_rectifier` | 3상 6펄스 브리지 정류기 | 선로 전환 | 가변 Auto · 1000 ms | 3상 AC, D, L/C/R | 부족 | 다상 전원 |
| `three_phase_grid_connected_pv_inverter` | 3상 계통 연계 PV 인버터 | 5 | 가변 DOPRI · 1 ms | 3상 AC, PV 전류원, IGBT/D, L/C/R, C-Script MPPT, dq PI, 열망 | 부족 | 전류원, 계통 제어, PV 제어, 다상 전원 |
| `three_phase_t_type_inverter` | 3상 3레벨 T형 인버터 | 20 | 가변 Auto · 1 ms | 3상 AC, MOSFET/D, L/C/R, PLL·dq·3레벨 변조, 열망 | 부족 | 순차 게이트, 전달함수, 계통 제어, 다상 전원 |
| `three_phase_voltage_source_inverter` | 3상 2레벨 VSI | 10(전력단) | 가변 DOPRI · 1 ms | DC/3상 AC, NMOS, L/C/R, SPWM·SVPWM, dq 변환 | 부족 | 순차 게이트, 계통 제어, 다상 전원 |
| `thyristor_chopper_circuit` | 단상 AC 위상 제어 | 선로 전환(50 Hz) | 가변 DOPRI · 1 ms | AC, SCR, L/R, 펄스 | 부족 | SCR |
| `thyristor_converter_2_pulse` | 단상 2펄스 제어 정류기 | 선로 전환 | 가변 DOPRI · 1 ms | AC, SCR, L/R, 2펄스 점호 | 부족 | SCR |
| `thyristor_converter_6_pulse` | 3상 6펄스 제어 정류기 | 선로 전환(50 Hz) | 가변 DOPRI · 2 ms | 3상 AC, SCR, DC·L/R, PLL·6펄스 점호 | 부족 | SCR, 계통 제어, 다상 전원 |
| `totem_pole_bridgeless_boost_pfc_converter` | 단상 단일 인덕터 토템폴 PFC | 100 | 가변 DOPRI · 1 ms | AC, NMOS 2개, 저주파 D 2개, L/C/R, PR·PI, PWM·ZOH | 부족 | 전달함수 |
| `two_stage_led_driver` | 승압 PFC+플라이백 LED 전원 | 200(공통 PWM) | 가변 DOPRI · 1 ms | AC, MOSFET/D, L/C/R, 변압기, LED 모델, 보상기 | 부족 | 권선, 전달함수, LED 모델 |
| `type2_and_type3_compensator_analysis_for_power_supplies` | 벅 전력단의 Type II/III 비교 | 600 | 가변 DOPRI · 1 ms | DC/전류원, NMOS, L/C/R, Op-Amp 보상기 및 PWM | 부족 | 전달함수, 전류원 |
| `vienna_rectifier_with_hysteresis_controller` | 3상 Vienna 정류기 | 가변(히스테리시스) | 가변 ode45 · 1 ms | 3상 AC, MOSFET/D, L/C/R, 전압 PI·릴레이 | 부족 | 순차 게이트, 다상 전원 |
| `voltage_source_inverter` | 3상 2레벨 VSI | 1(캐리어) | 가변 DOPRI · 1 ms | 3상 AC/DC, 전류원, IGBT 브리지, L/C/R, dq PI·과변조 | 부족 | 전류원, 계통 제어, 다상 전원 |
| `voltage_source_inverter_with_pre_charge` | 프리차지 포함 3상 VSI | 1(캐리어) | 가변 DOPRI · 1 ms | 3상 AC/DC, IGBT 브리지, L/C/R, 프리차지 스위치, dq PI | 부족 | 계통 제어, 다상 전원 |
| `watkins_johnson_converter` | 탭 권선 Watkins–Johnson DC-DC | 5 | 가변 ode45 · 0.01 ms | DC, MOSFET/D, L/C/R, 변압기, 펄스 | 부족 | 권선 |
| `z_source_inverter` | 3상 Z-source VSI | 10 | 가변 DOPRI · 1 ms | DC, IGBT/D, 임피던스망 L/C, PLL·dq 제어·슈트스루 | 부족 | 순차 게이트, 계통 제어 |

## 제외한 예제

| 예제 이름 | 제외 사유 |
| --- | --- |
| `boosted_motor_drive` | 승압단보다 모터 구동·기계 부하가 검증 대상이다. |
| `brushless_dc_machine` | BLDC 전동기 특성과 구동이 중심이다. |
| `dc_motor_drive_with_armature_chopper` | DC 전동기 전기자·기계 부하가 검증 대상이다. |
| `demo_plecs_spice` | 같은 벅의 SPICE 연동 시연이다. |
| `direct_flux_vector_control` | 전동기 자속 벡터 제어 시연이다. |
| `double_fed_induction_generator_wind_turbine` | 풍력 터빈과 이중여자 발전기 시스템 시연이다. |
| `electric_vehicle_with_active_damping` | 차량 구동계의 능동 감쇠 시연이다. |
| `frequency_response_of_passive_circuit` | 수동망 주파수 응답 시연이다. |
| `hvdc_transmission_system_with_mmcs` | MMC를 포함한 HVDC 송전망 시스템 시연이다. |
| `induction_machine_drive_controlled_with_dtc` | 유도 전동기 직접 토크 제어 시연이다. |
| `look_up_table_based_pmsm` | PMSM 룩업 테이블 모델 검증이 중심이다. |
| `low_pass_filter_circuits` | 수동·능동 필터 비교 시연이다. |
| `motor_drive_with_failure_modes` | 전동기 구동 고장 모드 시연이다. |
| `operational_amplifier_circuits` | 연산증폭기 회로 시연이다. |
| `permanent_magnet_synchronous_machine` | 영구자석 동기기 특성이 중심이다. |
| `plant_code_generation` | 6펄스 정류기의 플랜트 코드 생성 시연이다. 별도 정류기 예제가 있다. |
| `plecs_spice_dab` | DAB의 SPICE 분할·연동 시연이다. Standalone DAB를 후보로 뒀다. |
| `power_split_hybrid_vehicle_system` | 동력 분할 하이브리드 차량 시스템 시연이다. |
| `rainflow_counting` | 열 사이클 집계와 수명 평가가 중심이다. |
| `servo_drive_with_optimum_braking` | 서보의 기계 제동 시연이다. |
| `switched_reluctance_machine_10_8` | 10/8 SRM의 전동기 모델이 중심이다. |
| `switched_reluctance_machine_6_4` | 6/4 SRM의 전동기 모델이 중심이다. |
| `switched_reluctance_machine_8_6` | 8/6 SRM의 전동기 모델이 중심이다. |
| `switched_reluctance_machine_configurable` | 구성 가능한 SRM 모델이 중심이다. |
| `synchronous_generator_feeding_a_rectifier` | 정류기를 부하로 둔 동기 발전기 시연이다. |
| `three_phase_motor_drive_with_analysis_tools` | 모터 구동의 플랜트·제어 분석 시연이다. |
| `two_axle_vehicle_with_driving_profile` | 이축 차량의 주행 프로파일 시연이다. |
| `wind_power_system_pmsg` | 풍력 PMSG 시스템 시연이다. |
