# 등록 CLLC의 PLECS 검증

## 사전 등록

[#296](https://github.com/litzio/litzsim/issues/296)의 400 V 등록 운전점을 [CLLC 설계 기록](../spikes/2026-12-04-ideal-transformer.md#같은-조건의-plecs-비교)에 따라 비교한다. 입력은 [`cllc.litzsim`](../../examples/reference/cllc.litzsim)이며 0–20 µs를 실행한다. 100 kHz, 데드타임 200 ns, 400 V 고정 배터리, 파일에 지정된 주기 기동 초기값을 사용한다.

| 항목 | 사전 등록 값 |
| --- | --- |
| 비교 창 | 10–20 µs. 2.5 ns 공통 시간축에서 시간 가중 구적 및 절대 피크를 계산한다. 보간은 사건의 좌·우를 구분한다. |
| 주기 정착 | 0·10·20 µs의 같은 위상에서 오른쪽 저장 상태를 쓴다. 0→10 µs와 10→20 µs 각각에서 L1·L2·Lm 전류 채널별 변화 절댓값 ≤0.02 A, Cr1·Cr2 및 네 Coss의 전압 채널별 변화 절댓값 ≤0.4 V를 요구한다. 등록 척도 20 A·400 V의 0.1%다. 정착 실패 시 창을 옮기지 않고 해당 실행을 부적합으로 표시한다. |
| 전류·전력 L3 | 1차 탱크 절대 피크·RMS, 2차 탱크 RMS, 배터리 양극으로 유입되는 평균 전력, Lm 절대 피크에 상대 1%. 기준 절댓값이 0.2 A 또는 40 W 미만이면 각각 0.2 A 또는 40 W의 절대 한도를 쓴다. 평균 충전 전력은 양수여야 한다. |
| 사건 L3 | 0–20 µs 내부에서 대응 사건의 수·순서·방향이 같고 절대 시각차 ≤2.5 ns. 같은 시각의 대각선 소자는 함께 기록한다. 정류 시작·끝은 각 다이오드의 도통 상태 전환을 사건 행에서 읽는다. 관측 창에 걸쳐 이미 도통하거나 계속 도통하는 구간의 끝을 사건으로 세지 않는다. |
| ZVS | 네 턴온별 두 목표 Vds가 게이트 직전 0 V(표시 허용 4 µV)이고 대응 몸체 다이오드가 레일 접촉부터 게이트 직전까지 연속 도통해야 한다. 두 목표의 접촉 시각을 각각 대응시킨다. |
| 정밀 DOPRI | (RelTol, AbsTol, MaxStep)은 (10⁻⁷, 10⁻⁹, 2.5 ns), (10⁻⁹, 10⁻¹¹, 1.25 ns). 두 실행 모두 주기 정착을 충족하고 각 전류·전력 지표 변화가 L3 한도의 1/10 이내이며 사건 수·순서·방향이 같고 대응 사건 차가 ≤0.25 ns일 때 마지막 해를 기준으로 쓴다. 사건 좌우를 관측할 수 없으면 해당 기준은 미확보다. |
| 사다리와 L1 | BE·사다리꼴 모두 40/20/10/5/2.5 ns를 요청하고 실제 적용 스텝을 기록한다. h₀는 10 ns, 예제 원본 실행 설정은 2.5 ns다. 완주와 감사 위반·미측정·미확정·미해결 0, 최대 η ≤10⁻¹²가 필요하다. h*는 자신과 정확히 절반인 후보가 모두 L1·L3를 충족하는 최대 적용 스텝이다. |
| 속도 | 140 ms PFC와 같이 PLECS 제품 DOPRI(RelTol 10⁻³, AbsTol·InitStep Auto, MaxStep 20 ms, Refine 1)로 지정 격자 파형을 반환한다. 제품 DOPRI도 정밀해 대비 같은 L3를 충족할 때 사다리꼴 h*와 비교한다. 감사 끔 Release CLI 전체와 모델 로드 이후 PLECS RPC를 비교하고, 벽시계와 프로세스 CPU를 각각 병기한다. 전역 측정 잠금에서 예열 후 교대 5회 이상 중앙값을 쓰고, 짧은 CPU 표본은 누적 0.5 s 이상의 배치로 잰다. CLLC 속도 합격선은 소유자 결정 사항이다. |

사건 절대 한도는 200 ns 데드타임을 분해할 수 있도록 기존 CLLC 설계의 2.5 ns를 적용한다. [PFC의 소호 기준](reference-solver.md#독립-이산해로-정한-비교-격자)은 대응 사건의 절대 시각차를 쓰는 방식의 근거이고, #163의 [공개 기준](https://github.com/litzio/litzsim/issues/163#issuecomment-7406554090)과 [관측량 한도](https://github.com/litzio/litzsim/issues/163#issuecomment-7407848187)는 각각 동일 정확도 사다리와 내부 회귀를 다룬다.

## PLECS 회로와 실행 결과

[`litzsim_296_cllc.plecs`](plecs/litzsim_296_cllc.plecs)를 PLECS Standalone의 localhost:1080에서 `plecs.load`로 열고 정밀·추가 정밀·제품 DOPRI를 `plecs.simulate`로 각각 실행했다. 모델 로드는 성공했고 세 실행은 모두 `State/source dependence in components`와 `State/source-dependence during switching`으로 중단됐다. 반환 파형이 없어 기준 수렴과 외부 L3를 판정할 수 없다.

| 항목 | LitzSim | PLECS |
| --- | --- | --- |
| 송신 브리지 | 이상 NMOS 네 개, 각 D–S에 1 nF Coss | 이상 Switch 네 개와 역병렬 Diode 네 개, 같은 위치에 1 nF Coss 네 개 |
| 수신 정류기 | 이상 다이오드 네 개 | 0 V 순방향 강하·0 Ω Diode 네 개 |
| 두 탱크 | 각각 10 µH·0.4 µF, 커패시터 ESR 0.6 Ω | 각각 10 µH·0.4 µF, 각 Cr에 분리한 직렬 0.6 Ω |
| 변압기 | 무저장 `idealTransformer`, n=0.9, 1차 병렬 Lm 100 µH | Ideal Transformer의 권수 [0.9, 1], 내부 Lm=∞, 같은 외부 1차 병렬 Lm |
| 전원·부하 | 저항 0 Ω의 400 V 링크와 400 V 배터리 | 두 이상 400 V DC 전압원, 배터리 양극 유입 전류 계측 |
| 게이트 | 위상 이동 삼각파와 비교기 두 개 | 100 kHz, 듀티 0.48인 Pulse Generator 두 개, 지연 0.2 µs와 5.2 µs. 게이트만 분리한 RPC 진단에서 교대 순서와 데드타임을 확인했다. |
| 저장 초기값 | 파일에 등록한 L 전류 세 개, 공진 C 전압 두 개, Coss 전압 네 개 | 같은 입력값을 지정했다. 실제 초기화된 전력단 저장 상태는 RPC 오류로 확인하지 못했다. |

각 레그에서 두 Coss 전압과 이상 링크는 `V_Coss,상 + V_Coss,하 = 400 V`를 만족해야 한다. PLECS는 이 제약을 가진 `Bus/CAh/CAl`, `Bus/CBh/CBl`를 지목했다. 진단용으로 레그마다 하측에 2 nF만 두어 링크가 고정일 때 중점의 용량을 보존해도, 스위칭 시 `Bus/CBl`의 상태·전원 종속 오류가 남았다. 이 진단에는 `CBl` 전압 점프 오류도 포함됐다. [PLECS의 상태·전원 종속 진단](https://docs.plexim.com/plecs/5.0/using-plecs/error-messages/#state-source-dependency-of-components)

동일 회로에서 외부 검증을 계속하려면 이 종속 제약을 지원하는 기준 해석 경로가 필요하다. PLECS 이상 소자 경로를 유지해야 한다면 양쪽 모델에 동일한 유한 저항을 넣는 별도 운전점을 소유자가 먼저 결정해야 한다. 이 변경은 Coss 충·방전과 접촉 시각에 영향을 줄 수 있다.

## 재현

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
cargo build --release -p litzsim
python -B docs/reviews/plecs/run_cllc.py --work target/cllc-validation/plecs
python -B docs/reviews/plecs/run_cllc.py --work target/cllc-validation/ladder --cli target/release/litzsim.exe
```
