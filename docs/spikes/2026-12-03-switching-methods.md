# 전력전자 해석기의 스위칭 사건 처리와 실행 비용

2026-12-03 · [이슈 #217](https://github.com/litzio/litzsim/issues/217) · 전력단의 전환과 비교기 교차를 조사했다. 제어 표본과 PWM 갱신은 [샘플 시점](2026-11-28-sampling-soc.md), [PSIM 제어 주기](2026-11-30-psim-sample-rate.md), [아날로그 제어](2026-11-30-analog-control.md)를 따른다.

## 도구별 전환 처리

| 도구 | 스위치 모델과 행렬 재사용 | 사건 시각과 정밀도 | 다이오드·동시 사건·채터링 | 스텝 선택과 공개된 비교 근거 |
| --- | --- | --- | --- | --- |
| PSIM | v9 기본 스위치는 전환 과도를 생략한다. 도통 저항은 10 µΩ이고 병렬 RLC 가지가 없으면 10 MΩ을 병렬로 넣는다. 모드별 분해 재사용은 확인 필요. [가이드 §2.2](https://www.myway.co.jp/products/psim/dlfiles/pdf/PSIM_User_Manual_V9.0.2.pdf#page=18) | 고정 격자 사이의 전환 시각을 보간한다. 절대 시간 오차는 확인 필요. [§5.1](https://www.myway.co.jp/products/psim/dlfiles/pdf/PSIM_User_Manual_V9.0.2.pdf#page=174) | 순방향 전압이 소자 문턱을 넘으면 켜지고 전류가 0이 되면 꺼진다. 동시 사건 순서와 채터링 처리는 확인 필요. [§2.2.1](https://www.myway.co.jp/products/psim/dlfiles/pdf/PSIM_User_Manual_V9.0.2.pdf#page=18) | v9는 주기·펄스 폭·과도 시간 중 최솟값의 1/10 이하를 권한다. v12 가변 스텝은 전환 주변에서 작아진다. 같은 정확도에서의 시간 단축 수치는 확인 필요. [§5.1](https://www.myway.co.jp/products/psim/dlfiles/pdf/PSIM_User_Manual_V9.0.2.pdf#page=174) · [Altair Community 튜토리얼, 보조 자료](https://community.altair.com/discussion/38937/variable-time-step-intro) |
| PLECS | 이상 선형 소자와 스위치로 구성하면 모드마다 상태공간 행렬을 만든다. 방문한 모드의 행렬을 캐시에서 읽는다. [그림 23–24][plecs] | 가변 스텝은 사건 함수의 부호 변화를 찾아 첫 교차를 이분한다. 일반 고정 스텝에서는 표본 사이의 불연속을 놓칠 수 있다. 절대 시간 오차는 확인 필요. [Event Detection Loop][plecs] | 다이오드 전압과 전류로 점호·소호를 검출한다. 전환 후 측정값을 다시 계산해 모든 스위치가 안정될 때까지 반복한다. 같은 조합이 되풀이되면 중단한다. [그림 24][plecs] | 가변 스텝을 권한다. 고정 스텝에서는 간격을 줄여 관측량의 수렴을 확인한다. 공통 주기 비율과 동등 정확도 실행시간은 확인 필요. [Fixed-Step Simulation][plecs] |
| SIMBA | 이상 스위치 전환을 지원하고 전력단은 수정 절점 해석과 희소 행렬 풀이를 쓴다. 모드별 분해 캐시는 확인 필요. [Simulation Engine][simba] | 게이트·비교기의 다음 불연속을 예측해 직전까지 접근한 뒤 최소 스텝으로 전환을 지난다. 포워드 컨버터 예제의 100 ps는 최소 스텝 설정값이다. 근 오차 상한은 확인 필요. [NDETE][simba] | 전압·전류 영교차는 별도로 보간한다. 주 용도는 다이오드 전환이며 보간점에서 제어를 평가하지 않는다. 동시 사건·채터링은 확인 필요. [Zero-Crossing Switching Interpolation][simba] | 회로 시정수에 따라 간격을 바꾼다. 포워드 예제는 전환 전 약 2 µs, 직후 약 2 ns다. 공통 주기 비율은 확인 필요. 개발사는 프리뷰에서 약 10% 속도 개선을 보고했으나 비교 회로와 오차는 확인 필요. [OTSF][simba] · [26.02 Preview 4](https://www.simba.io/news) |
| PSCAD/EMTDC | 가지 컨덕턴스가 바뀌면 해당 서브시스템의 컨덕턴스 행렬을 다시 삼각 분해한다. 과거 조합의 분해 캐시는 확인 필요. [Interpolation and Switching][emtdc] | 고정 격자 안의 첫 사건으로 전압·전류를 선형 보간한다. 전환 후 한 스텝 전진해 추가 사건을 검사하고 원래 격자로 재동기한다. [그림 4-1][emtdc] | 다이오드 전류의 영교차로 소호한다. 최소 전진량은 스텝의 0.01%이고 이 범위의 전환을 묶는다. 전환 뒤 반 스텝 보간으로 사다리꼴 수치 진동을 제거한다. [예 4-1][emtdc] | HVDC 예에서 50 µs 고정 스텝의 정류기 점호각 변동이 보간 전 약 1°에서 보간 후 0.001° 미만으로 줄었다. 범용 주기 비율과 실행시간은 확인 필요. [그림 4-4][emtdc] |
| Simscape Electrical Specialized Power Systems (SPS) | powergui의 이상 스위치 방식을 끄면 전류원 모델에 유한 도통 저항과 병렬 스너버가 필요하다. 분해 캐시는 확인 필요. [powergui][sps] | 이산 보간 옵션은 두 표본 사이의 게이트 전환을 포착한다. 절대 시간 오차는 확인 필요. [powergui][sps] | 게이트 보간의 설명만으로 다이오드 소호 보간, 동시 전환 순서, 채터링 처리까지 확인하기 어렵다. [powergui][sps] | 연속·이산 선택이 있다. 5 kHz PWM 예에서 비보간 1 µs(주기의 1/200), 보간 20 µs(1/10)를 제시한다. 20배는 스텝 비율이다. 별도 벅 예제의 실행 속도 향상은 약 4배다. [powergui][sps] · [MathWorks 벅 예제, 보조 자료](https://www.mathworks.com/matlabcentral/fileexchange/48381-buck-converter-increased-accuracy-and-simulation-speed-using-interpolation-in-simpowersystems) |
| Simscape Electrical (Simscape 물리망) | 다이오드는 구간 선형·지수·표 모델을 지원한다. 고정 로컬 Partitioning 해석기는 작은 전환 선형계로 나눠 같은 구성의 역행렬을 재사용한다. [Diode][diode] · [Solver Configuration][local] | 연속 해석은 영교차·불연속에서 동적 상태를 고정하고 대수 변수와 미분을 다시 푼다. 절대 시간 오차는 확인 필요. [Transient Initialization][init] | 자연 전환은 선택한 전류–전압식에 달려 있다. 동시 다이오드의 처리 순서와 채터링 종료 조건은 확인 필요. [Diode][diode] · [해석 절차][init] | 전역 가변 또는 로컬 고정 스텝을 쓴다. 개발사의 PMSM 예제는 설정을 바꿔 분할 전후 시간을 재는 절차를 제공한다. 공통 주기 비율과 PFC 속도는 확인 필요. [로컬 설정][local] · [PMSM 예제](https://www.mathworks.com/help/simscape-electrical/ug/optimize-block-settings-for-simulations-that-use-the-partitioning-solver.html) |
| ngspice | SW/CSW는 제어 전압·전류에 따라 유한한 두 저항을 선택한다. 상태별 수치 분해 재사용은 확인 필요. [v45 §3.3, PDF p.91][spice] | 과도 해석에서 내부 스텝을 조절하고 최대 간격을 지정한다. 스위치 저항비가 크면 절단오차 설정 TRTOL을 줄이도록 권한다. 스위치 근의 시간 보증은 확인 필요. [§3.3·.TRAN][spice] | D 소자는 비선형 접합 모델이다. SW/CSW에는 히스테리시스를 지정할 수 있다. 동시 사건 우선순위는 확인 필요. [Switch·Junction Diodes][spice] | .TRAN의 최대 간격은 출력 간격과 구별한다. 주기 대비 권장값과 동등 오차 스위칭 벤치마크는 확인 필요. [과도 해석][spice] |

## LitzSim과의 차이

| 비교점 | LitzSim 현재 방식 | 업계 자료에서 비교할 수 있는 범위 |
| --- | --- | --- |
| 사건 시각 | 같은 시작 상태·적분법의 독립 이산 근과 1 ps 이내여야 한다. 연속해 오차는 h, h/2, h/4로 따로 본다. [커널 정확성 계약][kernel] | PSIM은 보간, PLECS는 첫 교차 이분을 설명한다. EMTDC의 0.01%는 사건 병합 폭이다. 예컨대 h=1 µs이면 100 ps이므로 1 ps 근 오차와 직접 비교할 수 없다. [PSIM §5.1][psim] · [PLECS][plecs] · [EMTDC][emtdc] |
| 도통 판정 | 부호·순서가 정해지면 배정밀도와 구간 산술로 수락한다. 동률·상쇄·랭크 불명 등으로 판정이 갈리면 정확 유리수 경로로 보낸다. [커널 계약][kernel] | PLECS는 모드를 반복 검사하고 ngspice 스위치는 모델의 히스테리시스를 쓴다. 두 자료에서 정확 유리수 위임 조건은 확인 필요. [PLECS][plecs] · [ngspice][spice] |
| 비교기 교차 시험 풀이 | 같은 시작 상태의 끝점·4등분점 풀이는 비교기들이 공유한다. 근 좁히기와 동시 사건 재평가에서는 회로를 다시 푼다. [PR #214 측정][p214] | PLECS도 중간 시각의 출력을 평가한다. SIMBA는 불연속을 먼저 예측한다. 다이오드 보간점에서 제어 평가를 생략하는 규칙까지 옮기면 LitzSim의 제어 순서가 달라질 수 있다. [PLECS][plecs] · [SIMBA][simba] |
| 모드 재사용 | 회로별로 실제 h 비트·동반식·축약 모드·가변 저항이 맞는 분해를 최대 32개 보관한다. RHS와 감사용 행은 다시 조립한다. [PR #212 측정][p212] | PLECS는 상태공간 행렬 집합을, Simscape Partitioning은 부분계 역행렬을 재사용한다. 캐시가 줄이는 연산이 다르다. [PLECS][plecs] · [Simscape][local] |

## 비용 절감 후보

아래 수치는 기존 PR의 감사 on 측정이다. 후보 적용 후의 단축률은 아직 측정하지 않았다. [제품 기준](../purpose.md#정확도와-속도)에 따라 대표 관측량의 목표는 PSIM 수준이며 KCL·KVL, L 전류·C 전하 연속성, 제어 순서를 지킨다.

| 후보 | 근거가 되는 도구 | 예상 비용 효과와 기존 측정 | 대표 관측량에 미칠 영향과 검증 | 필요한 소유자 결정 |
| --- | --- | --- | --- | --- |
| 비교기 근 구간 안에서 보간으로 다음 시험 시각을 제안하고, 부호로 구간을 좁힌다. 진전이 없으면 이분한다. | [PSIM][psim] · [EMTDC][emtdc] | 140 ms PFC의 BE 분할점 공유 후에도 근 좁히기 1,081,586회·누적 4.00 s가 남았다. 이 호출 수가 절감 대상이다. [#214][p214] | 첫 교차와 1 ps를 인증한 뒤 수락한다. 근 시각의 미세한 이동이 상별 전류 RMSE·역률·링크 리플에 미치는 영향을 대조한다. | 현 기준 안에서 같은 조건 PSIM 비교와 함께 시범 측정할지 결정한다. |
| 정확 재시작에서 반복되는 모드의 제약 소거 결과를 보관하고 현재 저장량으로 다시 판정한다. | [PLECS][plecs] · [Simscape][local] | 사다리꼴 PFC 140 ms는 국소 정확 평가로 39.23 → 12.45 s였다. PI 벅은 상태 불일치·자유 출력 각 3,000회가 남아 정확 모드 탐색에 5.09 s가 들었다. 이 중 반복 소거 비중을 먼저 잰다. [#216 제안·측정][p216] | 과거 부호를 재사용하면 소호 방향을 틀릴 수 있다. 현재 상태에서 우측 모드·전류 연속성·벅 출력 평균과 리플을 대조한다. | PI 벅의 정확 탐색을 후속 실험 대상으로 삼을지 결정한다. |
| 자주 방문하는 일반 모드의 상수 행까지 재사용해 RHS 갱신과 감사를 남긴다. | [PLECS][plecs] · [Simscape][local] | 21 ms 토템폴 BE는 분해 재사용으로 2,738 → 2,424 ms였다. 변경 전 조립은 경계당 17.35 µs였다. 현재 캐시 적중 시 남은 조립 시간만 줄일 수 있다. [#212][p212] | 같은 계수·연산 순서라면 파형이 같아야 한다. 가변 저항과 구간 길이가 바뀔 때 캐시를 구분하고 잔차·전류·링크 전압을 대조한다. | 캐시 메모리 증가와 전체 시간 절감을 함께 측정할지 결정한다. |

**추천안.** 140 ms PFC에서 보간을 비교기 시험 시각 제안에만 쓰는 첫 후보를 먼저 측정한다. 같은 회로·제어·초기조건·기록으로 기존 BE와 PSIM의 실행시간, 상별 전류 RMSE, 역률, 링크 리플과 전환 순서를 비교한다.

**미검증 범위.** 상용 도구를 직접 실행하지 않았다. 이슈의 PSIM 1–2 s는 체감값이며 동일 조건 실측은 확인 필요다. 도구별 절대 사건 오차, 표에 남긴 내부 구현, 다른 CPU와 운전점의 단축률도 확인 필요다. 1 ps 기준과 도통 판정 임계값 금지는 유지한다. 재검토 여부는 동일 조건 PSIM 비교 뒤 소유자가 정한다.

[psim]: https://www.myway.co.jp/products/psim/dlfiles/pdf/PSIM_User_Manual_V9.0.2.pdf#page=174
[plecs]: https://docs.plexim.com/plecs/latest/how-plecs-works/
[simba]: https://doc.simba.io/simulation_engine/
[emtdc]: https://www.pscad.com/webhelp/EMTDC/Advanced_Features/interpolation_and_switching.htm
[sps]: https://www.mathworks.com/help/releases/R2025b/sps/powersys/ref/powergui.html
[diode]: https://www.mathworks.com/help/simscape-electrical/ref/diode.html
[local]: https://www.mathworks.com/help/simscape/ref/solverconfiguration.html
[init]: https://www.mathworks.com/help/simscape/ug/how-simscape-simulation-works.html
[spice]: https://ngspice.sourceforge.io/docs/ngspice-45-manual.pdf
[kernel]: 2026-12-01-kernel-foundation.md#정확성-계약
[p212]: ../reviews/engine-benchmarks.md#일반-스텝의-행렬-분해-재사용
[p214]: ../reviews/engine-benchmarks.md#비교기-교차-탐색의-분할점-공유
[p216]: https://github.com/litzio/litzsim/pull/216
