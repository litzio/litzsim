# PLECS와 대표 회로 비교

[#226](https://github.com/litzio/litzsim/issues/226) · 2026-12-03 · LitzSim main `4e0fe819f268bc69b1773abc97faa6f4923512de`.

## 비교 조건

| 회로 | 해석·공통 기록 간격 h / 종료 | 초기조건과 전력단·제어 |
| --- | --- | --- |
| 단상 RL 브리지 | 10 µs / 20 ms | 상승 영교차에서 시작하는 100 V 피크·50 Hz, 선로 0.5 Ω, 직렬 0.1 H·10 Ω, 초기 0 A. |
| 기본 벅 | 0.1 µs / 1 ms | 5 V, 1 mH·1 µF·1 kΩ, 초기 0 A·0 V, 10 kHz·50% 펄스. |
| 아날로그 PI 벅 | 0.078125 µs / 30 ms | 12 V, 100 µH·220 µF·2.5 Ω, 초기 1.85 A·5 V, 10 ms에 5 Ω 병렬 투입. 5 V 지령, Kp=0.02, Ki=50, 적분 초기값 5/12, 출력 0.05–0.95, 100 kHz 0–1 상승 톱니파·위상 0. |
| 2상 토템폴 PFC | 1 µs / 140 ms | 240 V RMS·50 Hz, 상별 400 µH·0 A, 2.04 mF·400 V, 40 ms에 27.778→13.889 Ω. 62.5 kHz 0–1 상승 톱니파·위상 0/0.5 주기. 전압 PI Kp=0.00055, Ki=0.04, 초기 0.05 S, 0–0.2 S. 상별 전류 PI Kp=0.008, Ki=12, 초기 0, ±0.5. 지령은 계통 전압×G, 듀티는 계통 전압/400+음의 반주기 게이트−전류 PI. |

| 해석기 | 설정 |
| --- | --- |
| PLECS 5.0 Standalone 가변 | DOPRI, 상대 허용오차 10⁻³, 절대 허용오차·초기 스텝 Auto, 최대 스텝 20 ms, Refine 1. |
| PLECS 5.0 Standalone 고정 | Discrete, h는 위 표, 상태공간 이산화 기본 설정. |
| PLECS 공통 | 모델 초기조건, 도통 저항·순방향 강하·다이오드 점호 임계값 0, ZC step size 10⁻⁹(상대값). MOSFET과 역병렬 다이오드를 따로 배선했다. |
| LitzSim | Windows GNU Release CLI, `--no-audit`, main 기본 BE와 별도 소스 복사본에서 내부 적분법만 선택한 사다리꼴. CLI 계측 빌드는 해석 호출 시간과 별도 모드 기록도 출력한다. |

PLECS의 PI는 같은 제한과 조건부 적분 정지 규칙을 연속 상태로 구현했다. LitzSim은 수락 간격의 끝점 오차로 적분을 갱신한다. PLECS 고정 스텝의 제어 상태에는 전진 오일러가 적용된다. PFC 부하 계단은 PLECS에서 같은 값의 저항 병렬 투입으로 구현했다. [PLECS 해석기 설정](https://docs.plexim.com/plecs/5.0/using-plecs/simulation-parameters/) · [LitzSim PI 구현](../../crates/litzsim-core/src/solver/control.rs)

## 파형과 전환

각 관측량은 공통 기록 격자에서 계산했다. LitzSim 격자의 좌·우 기록 중 마지막 값을 썼다. 평균과 RMS는 사다리꼴 구적, 피크와 리플은 표본 최댓값과 최댓값−최솟값이다. Δ는 `100 × (관측값 − DOPRI값) / |DOPRI값|`이며 아래 표에서 관측량 순서대로 표시했다.

### 단상 RL 브리지

아래 표는 #182 구현 전의 비교다. 구현 후 양쪽 적분법의 20 ms 완주, 같은 DOPRI 격자와의 오차, 분담과 사건 시각은 [#182 구현 검증](../spikes/2026-12-02-inductive-bridge-sharing.md#182-구현-검증)에 기록했다.

| 해석기 | 평균 / RMS / 피크 (A) | Δ | 중첩 진입 → 이탈 (ms) |
| --- | --- | --- | --- |
| PLECS DOPRI | 3.578748 / 3.966415 / 5.784941 | — | 9.938088 → 10.061155 / 19.916224 → 종료까지 |
| PLECS Discrete | 3.578745 / 3.966411 / 5.784936 | -0.000081% / -0.00008095% / -0.00008061% | 9.940000 → 10.070000 / 19.920000 → 종료까지 |
| LitzSim BE | — | — | 9.938136에서 D1 우극한 전류 비유일 진단 |
| LitzSim 사다리꼴 | — | — | 9.940000에서 D4 전류 비유일(영 피벗) 진단 |

두 LitzSim 실행은 `nonUniqueCircuit`으로 중단했다. 중첩 진입을 시도한 시각과 진단은 표에 기록했다. DOPRI 기준 첫 진입·이탈의 Discrete 차이는 각각 +0.01924%, +0.08791%다. 10 ms에서 각 다이오드 전류는 DOPRI 약 1.932906 A, Discrete 약 1.932904 A였다.

브리지 중첩은 다이오드 네 개가 모두 도통한 구간이다. PLECS는 양쪽 해석기에서 중첩 중 전류를 `((I+J)/2, (I−J)/2, (I−J)/2, (I+J)/2)`로 보고했다. I는 부하 전류, J는 선로 전류이며 중첩 중 J=전원 전압/0.5 Ω이다. 이 식은 해당 배선의 비음 제약을 지키는 전류 제곱합 최소 분배다. [회로·소자 번호·분배식](../spikes/2026-12-02-inductive-bridge-sharing.md) · [#182](https://github.com/litzio/litzsim/issues/182)

### 벅

| 회로 | 해석기 | 평균 전압 / 피크 대 피크 리플 (V) | Δ |
| --- | --- | --- | --- |
| 기본 벅 | PLECS DOPRI | 4.555597 / 6.934916 | — |
| 기본 벅 | PLECS Discrete | 4.555596 / 6.934916 | -0.00001226% / -1.524e−12% |
| 기본 벅 | LitzSim BE | 4.557517 / 6.917941 | +0.04214% / -0.2448% |
| 기본 벅 | LitzSim 사다리꼴 | 4.555597 / 6.934912 | +0.000002714% / -0.00006354% |
| PI 벅 | PLECS DOPRI | 5.000002 / 0.807166 | — |
| PI 벅 | PLECS Discrete | 5.001779 / 0.860757 | +0.03554% / +6.639% |
| PI 벅 | LitzSim BE | 5.000002 / 0.806614 | -0.000005134% / -0.06847% |
| PI 벅 | LitzSim 사다리꼴 | 5.000002 / 0.807161 | +0.00000165% / -0.0007171% |

### 2상 토템폴 PFC

[PR #210](https://github.com/litzio/litzsim/pull/210)과 같은 계통 한 주기씩 두 창을 썼다. 역률은 계통 전압과 두 상 전류의 합으로 계산했다. 상전류 RMSE는 각 상의 추종 오차를 16 µs 스위칭 주기별로 사다리꼴 평균한 뒤 제곱평균제곱근을 구했다.

| 창 (ms) | 해석기 | 링크 평균 / 최대 편차 (V) | 역률 | 상 1 / 2 RMSE (A) | Δ (평균 / 편차 / 역률 / RMSE 1·2) |
| --- | --- | --- | --- | --- | --- |
| 20–40 | PLECS DOPRI | 399.687 / 11.870 | 0.993488 | 0.6585 / 0.6600 | — |
| 20–40 | PLECS Discrete | 400.279 / 11.382 | 0.992115 | 0.9874 / 0.9868 | +0.1481% / -4.113% / -0.1382% / +49.96% / +49.5% |
| 20–40 | LitzSim BE | 399.355 / 12.324 | 0.993423 | 0.6678 / 0.6693 | -0.08319% / +3.822% / -0.006499% / +1.414% / +1.41% |
| 20–40 | LitzSim 사다리꼴 | 399.688 / 11.869 | 0.993490 | 0.6579 / 0.6595 | +0.0001828% / -0.005696% / +0.0002499% / -0.0857% / -0.0847% |
| 120–140 | PLECS DOPRI | 399.328 / 23.878 | 0.993995 | 1.1859 / 1.1878 | — |
| 120–140 | PLECS Discrete | 399.330 / 23.937 | 0.993866 | 1.2852 / 1.2509 | +0.0004417% / +0.2455% / -0.01303% / +8.377% / +5.315% |
| 120–140 | LitzSim BE | 399.300 / 24.045 | 0.993992 | 1.1930 / 1.1949 | -0.00689% / +0.6998% / -0.0003822% / +0.6016% / +0.5989% |
| 120–140 | LitzSim 사다리꼴 | 399.327 / 23.879 | 0.993996 | 1.1852 / 1.1871 | -0.0001864% / +0.005585% / +0.00005694% / -0.06106% / -0.06089% |

### 스위치 전환

전환 시각은 0과 종료 시각 사이에서 게이트 또는 도통 벡터가 바뀐 표본의 시각이다. 동시 소자는 벡터 전환 한 건으로 세고 1 fs 이내에 연달아 기록된 행은 최종 상태를 썼다. PLECS는 지정 격자와 별도로 해석기 고유 시각의 출력을 받았다. 고정 스텝 표는 외부 출력에서 관측한 격자 시각을 나타낸다. LitzSim은 별도 실행에서 다음 구간의 출발 모드를 기록했다. 도통은 MOSFET 게이트 또는 역병렬 다이오드가 켜진 상태이며 부하 투입 스위치는 집계에서 제외했다.

| 회로 | 해석기 | 게이트 / 도통 전환 건수 | 첫 도통 전환 시각 (µs) |
| --- | --- | --- | --- |
| RL 브리지 | PLECS DOPRI | — / 3 | 9938.087682385, 10061.154954811, 19916.223661791 |
| RL 브리지 | PLECS Discrete | — / 4 | 10.000000000, 9940.000000000, 10070.000000000, 19920.000000000 |
| RL 브리지 | LitzSim BE | — / 0 (중단까지) | — |
| RL 브리지 | LitzSim 사다리꼴 | — / 0 (중단까지) | — |
| 기본 벅 | PLECS DOPRI | 19 / 26 | 50.000000000, 75.280748244, 169.348589690, 200.000000000 |
| 기본 벅 | PLECS Discrete | 19 / 26 | 50.000000000, 75.300000000, 169.400000000, 200.000000000 |
| 기본 벅 | LitzSim BE | 19 / 26 | 50.000000000, 75.251559639, 169.270726013, 200.000000000 |
| 기본 벅 | LitzSim 사다리꼴 | 19 / 26 | 50.000000000, 75.288056888, 169.362597384, 200.000000000 |
| PI 벅 | PLECS DOPRI | 5999 / 5999 | 4.166682692, 10.000000000, 14.166720485, 20.000000000 |
| PI 벅 | PLECS Discrete | 5999 / 5999 | 4.218750000, 10.000000000, 14.218750000, 20.000000000 |
| PI 벅 | LitzSim BE | 5999 / 5999 | 4.166672364, 10.000000000, 14.166710170, 20.000000000 |
| PI 벅 | LitzSim 사다리꼴 | 5999 / 5999 | 4.166682694, 10.000000000, 14.166720491, 20.000000000 |
| PFC | PLECS DOPRI | 34874 / 34874 | 8.000000000, 8.026439854, 16.000000000, 16.054794956 |
| PFC | PLECS Discrete | 33270 / 33270 | 1.000000000, 8.000000000, 9.000000000, 16.000000000 |
| PFC | LitzSim BE | 34866 / 34866 | 8.000000000, 8.026559156, 16.000000000, 16.055035646 |
| PFC | LitzSim 사다리꼴 | 34864 / 34864 | 8.000000000, 8.026436908, 16.000000000, 16.054790391 |

기본 벅의 첫 게이트 전환은 네 방법에서 50, 100, 150 µs다. PI 벅과 PFC의 첫 게이트 시각은 표의 첫 도통 시각과 같았다.

## 실행시간

초 단위 벽시계의 3회 중앙값이다. PLECS는 모델을 연 뒤 격자 파형을 돌려주는 JSON-RPC `plecs.simulate` 호출을 측정했다. LitzSim 전체 시간은 프로세스 시작부터 파형 파일 쓰기·JSON 출력·종료까지다. 해석 시간은 별도 계측 CLI에서 해석 호출부터 메모리 파형 반환까지다. Windows x64·Ryzen 5 5600X·Rust 1.100.0 GNU Release, 2026-12-03 15:54–15:59 KST 측정. 공유 PC에서 다른 빌드와 백그라운드 작업의 영향을 통제하지 않았다.

| 회로 | PLECS DOPRI | PLECS Discrete | LitzSim BE 전체 / 해석 | LitzSim 사다리꼴 전체 / 해석 |
| --- | --- | --- | --- | --- |
| RL 브리지 | 0.0392 | 0.0364 | 0.0231 / — (진단까지) | 0.0575 / — (진단까지) |
| 기본 벅 | 0.0676 | 0.0503 | 0.0386 / 0.0190 | 0.1313 / 0.1117 |
| PI 벅 | 4.7545 | 2.6252 | 1.7936 / 1.5715 | 7.8952 / 7.7186 |
| PFC | 4.3832 | 2.2449 | 9.5135 / 7.3628 | 7.7725 / 7.5616 |

PFC BE의 전체 시간은 원본 CLI에서 9.38–13.67 s, 별도 계측 CLI에서 7.42–7.59 s였다. 계측 CLI의 BE와 원본 CLI의 기록 파형을 바이트 단위로 대조했다.

## 관찰

1. **1 ps 기준.** 기본 벅의 첫 자연 소호 관측은 DOPRI 대비 BE가 약 29 ns 빠르고 사다리꼴이 약 7.3 ns 늦었다. PI 벅의 첫 게이트 하강 차이는 각각 약 10 ps와 1.6 ps였다. 이 차이에는 적분과 모델의 시각 차이가 포함되므로 [#224](https://github.com/litzio/litzsim/issues/224)의 이산 근 국소화 오차 상한은 이 비교로 판정할 수 없다.
2. **브리지 분배.** PLECS는 이상 브리지를 완주하며 중첩에서 제곱합 최소식과 같은 가지 전류를 보고했다. [#182](https://github.com/litzio/litzsim/issues/182)의 대표 분배를 구현할 때 사용할 외부 대조 사례다.
3. **속도.** 두 벅에서는 LitzSim BE의 전체 시간이 PLECS RPC보다 짧았고 PFC에서는 PLECS가 빨랐다. PFC의 Discrete는 DOPRI보다 빠른 조건에서 20–40 ms 두 상의 추종 RMSE가 약 50% 컸다.

## 미검증 범위

- 이 비교에서 RL 브리지의 LitzSim 종료 이후 파형과 이탈 시각을 얻지 못했다. PLECS의 내부 분배 알고리즘, 소자 순서 변경 시의 불변성, 유한 소자 저항에서의 실기 분담은 확인하지 않았다.
- 고정 스텝 내부 보간 시각, 각 근의 독립 오차 상한, PSIM·실기와의 대조와 간격 수렴은 확인하지 않았다. 측정 시간에는 PLECS 응답 직렬화·파싱과 LitzSim의 파일 쓰기 등 서로 다른 비용이 포함된다.

## 재현

저장소 루트에서 Python 3와 NumPy 2.x로 [RPC·CLI 실행 스크립트](plecs/run_comparison.py)와 [집계 스크립트](plecs/summarize.py)를 실행한다. RPC 스크립트는 각 모델을 고유한 이름의 임시 사본으로 열고 그 사본을 닫는다. `CASE`에는 `bridge_rl`, `buck`, `buck_analog_pi`, `pfc`를 넣는다.

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
cargo build --release -p litzsim --target-dir target
python docs/reviews/plecs/run_comparison.py CASE --work target/plecs-results --cli target/release/litzsim.exe

New-Item -ItemType Directory target/plecs-source
git archive --format=tar -o target/plecs-source.tar 4e0fe819
tar -xf target/plecs-source.tar -C target/plecs-source
python docs/reviews/plecs/prepare_cli.py target/plecs-source
cargo build --release -p litzsim --manifest-path target/plecs-source/Cargo.toml --target-dir target/plecs-build
$cli = "target/plecs-build/release/litzsim.exe"
python docs/reviews/plecs/run_comparison.py CASE --work target/plecs-results --skip-plecs --cli $cli --label be_solve --trace
Copy-Item target/plecs-results/CASE-be_solve.trace target/plecs-results/CASE-be.trace
$env:LITZSIM_COMPARE_TRAPEZOID = "1"
python docs/reviews/plecs/run_comparison.py CASE --work target/plecs-results --skip-plecs --cli $cli --label trap --trace
Remove-Item Env:LITZSIM_COMPARE_TRAPEZOID
python docs/reviews/plecs/summarize.py target/plecs-results CASE
```
