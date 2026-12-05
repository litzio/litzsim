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

### 외부 기준의 후속 사전 등록

먼저 400 V 이상 전원과 4개 Coss의 방정식을 유지한 채 PLECS의 Auto·RADAU·Discrete(2.5 ns), 저항 0 Ω의 MOSFET 블록과 상수 400 V로 구동한 Controlled Voltage Source를 진단한다. 정확도·시간 판정에는 위에서 등록한 DOPRI를 쓴다. 후보 표현에서도 상태·전원 종속 제약을 해소하지 못하면 아래 입력을 순서대로 시도한다. 등록 예제와 #301 인수 입력은 그대로 둔다.

| 비교 입력 | 양쪽 공통 변경 및 사전 근거 |
| --- | --- |
| 링크 직렬 저항 | Bus의 400 V 이상 전원에 **10 mΩ**을 직렬로 둔다. 20 A에 대한 전압 강하 0.20 V는 400 V의 0.05%다. 초기 전압과 Coss를 유지한다. 자유 레그의 400 V 이동에 필요한 전하 0.8 µC가 초기 약 17.4 A에서 약 46 ns에 이동하는 척도이므로 200 ns 데드타임에 충분한 여유가 남을 것으로 예상한다. |
| 충전 DC 링크 | 직렬 저항 모델이 등록 정밀 DOPRI 두 설정에서 이용 가능한 기준을 내지 못하면 Bus 전원을 **400 V로 초기화한 2 mF** 이상 링크 커패시터로 교체한다. 20 A가 20 µs 동안 계속 공급되어도 전압 변화의 척도는 0.20 V다. 배터리는 400 V 이상 전원을 유지하며, 같은 정착 전압 한도 0.4 V를 링크 커패시터에도 적용한다. |

각 입력에서 ZVS 연속 도통과 정류 사건의 수·순서·방향으로 같은 동작 범주인지 확인한다. 정착, 사건 한도, 창, 사다리는 위 등록값을 그대로 적용한다. 해당 PLECS 파형이 기준 수렴을 통과한 경우 같은 입력의 사다리와 외부 L3를 판정한다.

2 mF 링크에서 정밀 DOPRI가 `CAh`·`CBl`의 약 −1.16 nV에서 0 V로의 전환을 거절했다. 이상 다이오드의 접촉 조건은 0 V이며, 접촉 전 자유 구간의 전압은 연속이다. PLECS Switch Manager의 상대 영교차 내부 간격 `ZCStepSize`를 `10⁻⁹`에서 `10⁻¹²`로 줄이는 보정 진단을 등록한다. 약 1,000배 작은 탐색 이동으로 전압 잔차가 pV 크기가 되는지 확인한다. 두 정밀 실행의 RelTol·AbsTol·MaxStep과 L3 한도를 유지하고, 제품 실행은 종전 설정을 사용한다. [PLECS 사용자 매뉴얼](https://www.plexim.com/files/plecsmanual.pdf#page=161)

전원 직렬 저항과 충전 링크 모두 정밀 DOPRI에서 기준해를 제공하지 못했고, 영교차 간격 축소 후에도 저장 전압 불연속 진단이 남았다. 세 번째 비교 입력은 **400 V 이상 링크를 유지하고 네 Coss 각각에 직렬 ESR 1 Ω**만 추가한다. 이 저항이 전원에 대한 저장 전압의 직접 제약과 스위칭 시 커패시터 자체의 직접 단락을 모두 제거한다. `R×Coss`는 1 ns로 데드타임의 0.5%이고 자유 구간의 초기 추정 저항 전압은 소자당 약 8.7 V로 400 V의 약 2.2%다. 유한 ESR의 영향은 양쪽 회로에 동일하게 적용하고, 기존과 같은 ZVS·정류 범주인지는 실행에서 확인한다. 정착에는 ESR을 뺀 저장 전압을, ZVS에는 외부 스위치 단자 전압을 쓴다.

2 mF 링크의 초기 구간을 LitzSim에서도 확인한 뒤, PLECS에서 국소 보간에 쓰이는 시간 구간을 줄이는 진단을 추가한다. 원래 두 정밀 실행의 RelTol·AbsTol을 유지하면서 MaxStep을 각각 **0.125 / 0.0625 ns**로 줄인다. 이 쌍도 원래의 수렴·정착·사건 기준으로 판정한다.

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

각 레그에서 두 Coss 전압과 이상 링크는 `V_Coss,상 + V_Coss,하 = 400 V`를 만족해야 한다. PLECS는 이 제약을 가진 `Bus/CAh/CAl`, `Bus/CBh/CBl`를 지목했다. 링크 전압이 고정이면 레그 중점으로 들어가는 두 Coss 전류의 합은 `(Coss,상 + Coss,하) × dVleg/dt`다. 이 관계로 진단용 모델의 레그마다 하측에 2 nF만 두었는데, 스위칭 시 `Bus/CBl`의 상태·전원 종속 오류가 남았다. 축소 모델에는 `CBl` 전압 점프 오류도 있었다. [PLECS의 상태·전원 종속 진단](https://docs.plexim.com/plecs/5.0/using-plecs/error-messages/#state-source-dependency-of-components)

### 후속 진단과 비교 전용 입력

모든 실행은 localhost RPC로 수행했다. 아래 표에서 정밀·추가 정밀 DOPRI는 사전 등록의 두 설정이고, 확장 정밀도는 PLECS의 `ExtendedMatrixPrecision=1`이다.

| 입력 | 설정 | 확인한 결과 |
| --- | --- | --- |
| 등록 이상 회로 | DOPRI 정밀·추가 정밀·제품, Auto, RADAU, Discrete 2.5 ns | `Bus`와 두 레그 Coss의 `State/source dependence in components` 및 스위칭 중 상태·전원 종속 |
| 등록 이상 회로 | 네 이상 Switch를 Ron=0 MOSFET으로 교체, 역병렬 다이오드 유지 | 정밀 DOPRI에서 같은 상태·전원 종속 |
| 등록 이상 회로 | Bus를 Constant 400 V + Controlled Voltage Source로 교체 | 정밀 DOPRI에서 같은 상태·전원 종속 |
| 등록 이상 회로 | 레그마다 하측 2 nF로 좌표 축소 | 스위칭 중 `Bus/CBl` 상태·전원 종속 및 `CBl` 전압 점프 |
| Bus 직렬 10 mΩ | DOPRI 정밀·추가 정밀·제품, 영교차 간격 축소, 확장 정밀도, RADAU | DOPRI 정밀·제품에서 강성 진단. 추가 정밀은 약 −10.8 pV → 0 V의 `CAl`·`CBh` 점프로 거절했다. 영교차 간격 축소·확장 정밀도에서도 해가 확보되지 않았고 RADAU도 상태 불연속으로 중단됐다. |
| 400 V로 충전한 2 mF 링크 | 같은 DOPRI·보정·RADAU 경로 | 제품 DOPRI는 20 µs 완주. 정밀 DOPRI 두 설정은 `CAh`·`CBl`의 약 −1.16 nV → 0 V 점프로 거절했다. 영교차 간격 축소·확장 정밀도·RADAU에서도 정밀해가 없었다. |
| 400 V로 충전한 2 mF 링크 | 기존 정밀 RelTol·AbsTol, MaxStep 0.125 / 0.0625 ns | 두 실행 모두 상태 불연속으로 중단됐다. 0.125 ns에서 `CAh`·`CBl`이 약 −1.166 nV → 0 V, 0.0625 ns에서 `CAl`·`CBh`가 약 −10.81 pV → 0 V였다. |
| Coss마다 1 Ω ESR, 400 V 링크 유지 | DOPRI 정밀·추가 정밀·제품 및 제품 고유 시각 | 모두 20 µs 완주. 두 정밀 실행은 정착과 기준 수렴을, 제품 DOPRI는 같은 L3를 충족했다. |

ESR 비교 파일은 [`cllc-esr.litzsim`](plecs/cllc-esr.litzsim)과 [`litzsim_296_cllc_esr.plecs`](plecs/litzsim_296_cllc_esr.plecs)다. LitzSim은 각 Coss의 ESR 필드를 사용하고, PLECS는 동일 1 Ω 저항을 각 Coss와 직렬로 연결한다. PLECS에서 ZVS 단자 전압은 `vCoss + 1 Ω × iCoss`로, LitzSim에서 정착용 저장 전압은 `vDS − 1 Ω × iCoss`로 계산했다. 다른 조건은 위 원본 비교 표와 같다.

| ESR 비교 지표 | PLECS 정밀 | PLECS 추가 정밀 | PLECS 제품 |
| --- | ---: | ---: | ---: |
| 1차 피크 (A) | 18.678756 | 18.678756 | 18.678756 |
| 1차 RMS (A) | 13.423572 | 13.423572 | 13.423572 |
| 2차 RMS (A) | 9.851413 | 9.851413 | 9.851413 |
| 평균 충전 전력 (W) | 3640.624831 | 3640.624831 | 3640.624831 |
| Lm 피크 (A) | 8.951029 | 8.951029 | 8.951029 |
| 주기 최대 변화 (A / V) | 0.007208 / 0.041907 | 0.007208 / 0.041907 | 0.007208 / 0.041907 |

정밀 두 실행의 최대 관측량 변화는 L3 한도의 8.75×10⁻¹¹배, 대응 사건의 최대 시각차는 3.95×10⁻¹⁰ ns였다. PLECS 고유 시각에 나온 1 fs 이내의 좌우 표본 쌍을 사용했다. 두 정밀 실행과 제품 실행에서 네 턴온의 Vds는 0 V였고 각 목표 몸체 다이오드는 접촉부터 게이트 직전까지 계속 도통했다. 추가 정밀해의 접촉은 게이트 해제 뒤 46.143–46.160 ns, 네 정류 반전은 194.744–194.976 ns였으며 대각선 순서·방향은 등록 회로와 같았다. 제품 실행의 최대 사건 차는 2.55×10⁻¹⁰ ns였다.

| ESR 비교의 요청 스텝 (ns) | BE | 사다리꼴 | 두 적분법의 진단 구간 (ns) |
| ---: | --- | --- | --- |
| 40 | `insufficientPrecision` | `insufficientPrecision` | 40–80 |
| 20 | `insufficientPrecision` | `insufficientPrecision` | 40–60 |
| 10 | `insufficientPrecision` | `insufficientPrecision` | 40–50 |
| 5 | `insufficientPrecision` | `insufficientPrecision` | 190–195 |
| 2.5 | `insufficientPrecision` | `insufficientPrecision` | 192.5–195 |

LitzSim은 각 실행을 `T1`을 포함한 정류 모드의 구간 인증 실패로 종료했다. 큰 격자의 오류 구간은 PLECS의 첫 송신 레일 접촉을, 작은 격자의 오류 구간은 첫 수신 대각선 반전을 포함한다. [변압기 회로의 구간 수락 조건](../../crates/litzsim-core/src/solver/natural.rs#L328)이 미확정 구간에서 중단을 반환하는 것을 코드에서 확인했다. ESR 비교의 L1 감사와 정착은 10건 모두 미확보다. 이 결과는 [구간 인증 후속 이슈 #310](https://github.com/litzio/litzsim/issues/310)에 기록했다. 이상 회로의 BE 저장 이력 문제 [#309](https://github.com/litzio/litzsim/issues/309)와 별개로 재현된다.

[#305](https://github.com/litzio/litzsim/pull/305)의 head `2a5ac7ad271577de578fe5e02578c62e55e85bf8`도 별도 GNU Release 빌드로 같은 ESR 회로의 사다리꼴 10 ns를 한 번 실행했다. 40–50 ns의 `insufficientPrecision`, `T1` 및 진단 문구가 기준 main과 일치했고 파형 파일은 생성되지 않았다. 이 head의 BE와 다른 스텝은 미검증이다.

직렬 10 mΩ과 충전 2 mF 링크는 별도 초기 진단으로 LitzSim 사다리꼴 40·20 ns를 250 ns까지 실행했다. 4건 모두 첫 레일 접촉과 정류 반전을 포함하는 구간을 완주했고 L1을 통과했다. 최대 η는 1.05×10⁻¹⁶ 이하다. 이 짧은 진단에서 10–20 µs 정착이나 L3를 판정할 수는 없다.

## LitzSim 사다리

`3cf4c64`의 Windows GNU Release CLI를 감사 켬으로 사용했다. 공진 C의 전압은 CLI 단자 전압에서 각 탱크의 `0.6 Ω × iL`을 빼서 저장 전압으로 환산했다. PLECS 기준이 확보되지 않아 아래 수치는 LitzSim 단독 관측이다.

계측 채널을 추가하기 전 예제 원본도 2.5 ns 사다리꼴로 완주했다. 8,025행에서 L1을 통과했고 최대 η는 9.95×10⁻¹⁷이었다. 파형 SHA-256 `cc9e775e27a0864061b372ed5aa3606bd4a881e88850aaed81ce7a0aaaa30af1`은 #303의 원본 파형과 일치한다. 채널을 추가한 사다리 실행과도 공통 16개 채널의 8,025행이 일치했다. [#303 원본 대조](https://github.com/litzio/litzsim/pull/303)

| 방식 · 적용 스텝 | 완주 행 | L1 저장량 점프 항목 | 최대 η | 주기 Δi 최대 (A) | 주기 Δv 최대 (V) | 정착 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| BE · 40 ns | 525 | 1 | 9.22×10⁻¹⁷ | 0.603119 | 1.818603 | 미충족 |
| BE · 20 ns | 1,025 | 1 | 3.14×10⁻¹⁶ | 0.315795 | 0.923325 | 미충족 |
| BE · 10 ns | 2,025 | 1 | 9.60×10⁻¹⁷ | 0.163209 | 0.466536 | 미충족 |
| BE · 5 ns | 4,025 | 1 | 9.90×10⁻¹⁷ | 0.082138 | 0.234116 | 미충족 |
| BE · 2.5 ns | 8,025 | 1 | 1.01×10⁻¹⁶ | 0.041465 | 0.117383 | 미충족 |
| 사다리꼴 · 40 ns | 525 | 0 | 1.02×10⁻¹⁶ | 0.002359 | 0.033014 | 충족 |
| 사다리꼴 · 20 ns | 1,025 | 0 | 1.00×10⁻¹⁶ | 0.000601 | 0.008429 | 충족 |
| 사다리꼴 · 10 ns | 2,025 | 0 | 8.93×10⁻¹⁷ | 0.000158 | 0.002220 | 충족 |
| 사다리꼴 · 5 ns | 4,025 | 0 | 9.84×10⁻¹⁷ | 0.000041 | 0.000574 | 충족 |
| 사다리꼴 · 2.5 ns | 8,025 | 0 | 9.95×10⁻¹⁷ | 0.000010 | 0.000146 | 충족 |

10건 모두 요청 스텝으로 20 µs까지 완주했다. 행 위반·미측정·미확정·미해결 및 음의 정류 여유는 모두 0이다. 저장량 점프 항목은 감사의 커패시터 전압과 인덕터 전류 중 0보다 큰 최댓값을 기록한 항목 수다. 사다리꼴 다섯 스텝은 L1과 정착을 통과했다. BE 다섯 스텝은 저장량 점프와 정착 기준 초과를 기록했다.

BE 10 ns의 감사 최댓값은 5 µs 게이트 해제에서 `CAh`의 86.569 µV였다. 그 시각의 파형 좌우 행에는 모두 400 V가 기록됐다. 해제 직전의 1차 전류 17.3138 A를 레그 용량 2 nF와 `EDGE_SETTLE × 10 ns = 10 fs`에 적용하면 `i × Δt/C ≈ 86.569 µV`다. 코드에서 BE 명령 에지의 양의 시험 풀이와 h=0 풀이가 같은 시스템을 쓰고, 변압기 모드 탐색은 `exact_endpoints`를 비우지 않은 채 추가한다. 이후 저장량 수락이 앞의 일치 항목을 소비하므로, 양의 시험 풀이의 끝값이 저장 이력에 섞이는 경로가 관측된 크기와 맞는다. 시험 저장 좌표의 유입을 막고 파형·감사·후속 이력을 함께 확인하는 엔진 이슈 [#309](https://github.com/litzio/litzsim/issues/309)에 기록했다. [BE 에지 풀이](../../crates/litzsim-core/src/solver.rs#L832) · [정확 모드 저장 좌표](../../crates/litzsim-core/src/solver/mode_search.rs#L251) · [저장량 수락](../../crates/litzsim-core/src/solver/constitutive.rs#L339)

| 방식 · 적용 스텝 | 1차 피크 (A) | 1차 RMS (A) | 2차 RMS (A) | 평균 충전 전력 (W) | Lm 피크 (A) |
| --- | ---: | ---: | ---: | ---: | ---: |
| PLECS 정밀 DOPRI | 미확보 | 미확보 | 미확보 | 미확보 | 미확보 |
| BE · 40 ns | 17.900292 | 12.845567 | 9.309442 | 3443.108 | 8.979637 |
| BE · 20 ns | 18.275540 | 13.124298 | 9.570722 | 3538.382 | 8.965359 |
| BE · 10 ns | 18.472828 | 13.271320 | 9.708661 | 3588.645 | 8.958512 |
| BE · 5 ns | 18.575477 | 13.347600 | 9.780397 | 3614.772 | 8.954861 |
| BE · 2.5 ns | 18.627041 | 13.385935 | 9.816423 | 3627.893 | 8.953239 |
| 사다리꼴 · 40 ns | 18.674260 | 13.418816 | 9.847822 | 3639.188 | 8.951939 |
| 사다리꼴 · 20 ns | 18.678176 | 13.423234 | 9.851627 | 3640.676 | 8.951698 |
| 사다리꼴 · 10 ns | 18.678993 | 13.424350 | 9.852588 | 3641.051 | 8.951638 |
| 사다리꼴 · 5 ns | 18.679210 | 13.424646 | 9.852841 | 3641.150 | 8.951621 |
| 사다리꼴 · 2.5 ns | 18.679266 | 13.424722 | 9.852906 | 3641.175 | 8.951617 |

등록 스텝 10 ns에서 네 턴온의 두 목표 Vds는 두 적분법 모두 게이트 직전 0 V였고, 해당 몸체 다이오드는 접촉 행부터 게이트 직전까지 계속 도통했다. 표에서 각 ZVS 시각은 같은 시각에 접촉한 두 목표를 나타낸다. 정류 시각은 이전 대각선 도통 종료와 다음 대각선 도통 시작을 함께 나타낸다. `+` 대각선은 DAp·DnB, `−` 대각선은 DBp·DnA이다.

| 게이트 (µs) | 목표 | 정류 방향 | BE ZVS / 정류 (µs) | 사다리꼴 ZVS / 정류 (µs) | PLECS |
| ---: | --- | --- | --- | --- | --- |
| 0.2 | Al·Bh | + → − | 0.047861113 / 0.191954528 | 0.047098376 / 0.195823166 | 미확보 |
| 5.2 | Ah·Bl | − → + | 5.048201440 / 5.189388230 | 5.047098109 / 5.195828091 | 미확보 |
| 10.2 | Al·Bh | + → − | 10.048332499 / 10.188617376 | 10.047098461 / 10.195824676 | 미확보 |
| 15.2 | Ah·Bl | − → + | 15.048423450 / 15.188295970 | 15.047098658 / 15.195823184 | 미확보 |

## 동일 정확도 실행시간과 미검증 범위

| 경로 | 벽시계 (s) | 프로세스 CPU (s) | 절대시간 비율 |
| --- | --- | --- | --- |
| LitzSim 사다리꼴 h* · 감사 끔 | 미측정 | 미측정 | — |
| PLECS 제품 DOPRI · 지정 격자 | 미측정 | 미측정 | — |

이상 회로에서는 PLECS 정밀해를 확보하지 못했다. ESR 비교에서는 PLECS 기준해와 제품 DOPRI의 정확도를 확인했으나 LitzSim이 사다리 전 구간에서 중단됐다. 동일 입력에서 두 해석기가 모두 충족한 L3와 h*가 확보되지 않아 실행시간 표본을 수집하지 않았다. 이 결과는 등록 조건에서 출발한 400 V 웜 스타트에 해당한다. 냉기동·경부하·미도달 ZVS·폐루프는 이 외부 비교 범위에 포함되지 않는다.

## 재현

공유 PC에서는 빌드와 비계측 실행 전에 측정 창이 비었는지 확인한다. 진단 스크립트는 전역 잠금의 획득 가능 여부를 확인한 뒤 즉시 놓고 실행한다. CPU 비용을 잴 때만 시간 표본 수집 구간 전체에서 잠금을 보유한다.

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
cargo build --release -p litzsim
target/release/litzsim.exe run examples/reference/cllc.litzsim target/cllc-original.wave --audit
python -B docs/reviews/plecs/run_cllc.py --work target/cllc-validation/plecs
python -B docs/reviews/plecs/run_cllc.py --work target/cllc-validation/ladder --cli target/release/litzsim.exe
python -B docs/reviews/plecs/diagnose_cllc.py exact --work target/cllc-validation/exact-diagnostics
python -B docs/reviews/plecs/diagnose_cllc.py rbus --work target/cllc-validation/rbus-diagnostics
python -B docs/reviews/plecs/diagnose_cllc.py clink --work target/cllc-validation/clink-diagnostics
python -B docs/reviews/plecs/run_cllc.py --esr --work target/cllc-validation/esr-reference
python -B docs/reviews/plecs/run_cllc.py --esr --work target/cllc-validation/esr-ladder --cli target/release/litzsim.exe
python -B docs/reviews/plecs/compare_cllc.py target/cllc-validation/esr-reference target/cllc-validation/esr-ladder target/cllc-validation/esr-score.json
```
