# LitzSim 문서

## 사용 안내

- [화면에서 회로 편집하기](guide/editor.md)
- [AC 스윕과 보드선도](guide/editor.md#ac-스윕과-보드선도)
- [계단 응답 비교](guide/editor.md#계단-응답)
- [화면에서 파형 보기](guide/waveform.md)
- [CLI로 회로 편집·해석하기](guide/cli.md)
- [제어 신호와 제어 블록](guide/control.md)
- [디지털 PWM](guide/digital-pwm.md)
- [백그라운드 실행과 파형 조회](guide/runs.md)
- [LitzSim 파일 형식](guide/file-format.md)
- [버전별 변경 내역](../CHANGELOG.md)

## 설계와 검증

| 문서 | 성격 | 여기서 답하는 질문 |
| --- | --- | --- |
| [이슈 작성 규칙](contributing/issues.md) | 기여 절차 | 이슈를 어떤 정보로 등록하고 검사하는가? |
| [제품 목적](purpose.md) | 제품 방향 | 누가 어떤 회로 실험을 수행하는가? |
| [랜딩 페이지](../site/README.md) | 게시물 · 편집 규칙 | 소개 페이지를 어떻게 고치고, 그림·데이터·글꼴을 어떻게 다시 만들며, 수치의 근거는 어디인가? |
| [Rust 재구축](rebuild.md) | 현재 계획 · 인수 기준 | 무엇을 보관했고, 새 구현은 어떤 기준을 다시 통과해야 하는가? |
| [회로도 기하 규약](layout.md) | 코어 · CLI 계약 | 회로도 좌표, 단자, 교차, 라벨, 진단을 어떻게 해석하는가? |
| [부품 기호와 배치 규칙](design-rules.md) | 디자인 규칙 | 새 부품의 기호·단자와 회로 배치를 어떻게 정하고 배선을 어떻게 그리는가? |
| [편집기 화면 규칙](ui-rules.md) | 화면 규칙 | 기능별 자리와 용어를 어떻게 정하고 새 자리를 어떻게 승인받는가? |
| [1차 MVP 범위와 PR 계획](mvp.md) | 보관 · C++·Qt MVP 계획 | 회로 작성·해석 검증·대용량 파형 탐색을 어떤 순서와 기준으로 구현하는가? |
| [리치오와 LitzSim 화면 검토](reviews/desktop-shell.md) | 보관 · Qt 화면 비교 | 탐색기·탭·글꼴·아이콘을 실제 렌더링에서 어떻게 계승했는가? |
| [MVP 검증 기록](reviews/pfc-validation.md) | 보관 · 검증 기준값 | 해석해, 스위칭·평균 비교, 대용량 파형 성능은 어떤 조건에서 측정했는가? |
| [이중루프 벅 검증 기록](reviews/buck-dual-loop.md) | Rust · 수치·Host 검증 | 소프트스타트와 CCM 부하 계단에서 이중루프 벅이 사전 합격 기준을 충족하는가? |
| [2상 토템폴 PFC 전류·전압 제어](reviews/totem-pole-current-control.md) | Rust · 검증 기록 | 영교차 전류 인계와 50% → 100% 부하 계단에서 추종 오차·역률·링크 편차와 정착 시간은 얼마인가? |
| [대표 회로의 연속해 기준](reviews/reference-solver.md) | Rust · 시험 기준 | 브리지 PFC의 THD·역률·리플과 결합 권선·CLLC의 전류·ZVS·충전 전력을 어떤 독립해와 비교하는가? |
| [엔진 기준 회로 검증 기록](reviews/engine-benchmarks.md) | Rust · 독립 기준해·감사 | 공진 진폭과 소호 시각은 독립해에서 얼마나 벗어나며 예제 감사값은 어떻게 분포하는가? |
| [사다리꼴 공개 기준 재측정](reviews/release-criterion-result-2026-12-04.md) | 실측 · 공개 판정 | 현재 main이 같은 정확도의 시간 한도와 안전·외부 속도 기준을 충족하는가? |
| [v6 사다리꼴 공개 기준 판정](reviews/release-criterion-v6-result.md) | 실측 · v6 공개 | v6의 대표 회로가 사전 등록한 공개 조건과 파형 회귀를 통과했는가? |
| [해석기 회귀 검증](reviews/release-criterion/README.md) | 기본 커널 · 비교 절차 | 예제 관측량과 실행시간의 전후 차이를 어떻게 확인하고 PSIM과 언제 다시 대조하는가? |
| [대표 회로 실행 안정성 점검](reviews/stability-audit.md) | Rust · 실행 감사 | 기본 예제와 흔한 변형은 두 적분법과 두 간격에서 어디까지 실행되는가? |
| [PLECS와 대표 회로 비교](reviews/plecs-comparison.md) | Rust · 외부 해석기 실측 | 같은 회로의 파형·전환·실행시간은 PLECS와 얼마나 다른가? |
| [등록 CLLC의 PLECS 검증](reviews/cllc-validation.md) | Rust · 외부 검증 | 등록 이상 회로의 기준해 확보 결과와 Coss 1 Ω ESR 변형의 L3·동일 정확도 실행시간은 무엇인가? |
| [디지털 PWM 1단계 검증](reviews/digital-pwm-validation.md) | Rust · 사건 시험·외부 검증 | 손 계산 시각표와 PLECS 대조에서 SOC·ISR·로드·데드타임과 동기 벅 L3가 합격선을 충족하는가? |
| [연속 전달함수 검증](reviews/transfer-function-validation.md) | Rust · 해석해·외부 검증 | 연속 전달함수가 해석해 판정선과 PLECS 연속 보상기 벅 L3를 충족하고 기존 회로를 바꾸지 않는가? |
| [NOT 게이트 검증](reviews/not-gate-validation.md) | Rust · 시험·외부 검증 | NOT 게이트가 PLECS 진리값을 따르고 반전 게이트를 같은 경계에서 전환하며 기존 회로를 바꾸지 않는가? |
| [저듀티 동기 벅 정류 모드 인증 실패](reviews/low-duty-sync-buck.md) | Rust · 원인·수정·외부 검증 | 0.1→0.9 램프 동기 벅이 35 µs에서 왜 멈췄고, 수정 후 L1과 PLECS L3를 충족하는가? |
| [PLECS 예제 기반 대표 회로 조사](reviews/plecs-demo-baseline.md) | 외부 기준선 · 제안 및 시범 | 어떤 설치 예제를 대표 회로로 삼고 같은 이상 부스트 회로를 두 도구에서 어떻게 비교하는가? |
| [Rust 플러그인 아키텍처](spikes/2026-11-26-rust-plugin-architecture.md) | 1차 구현 설계 | 코어를 어떻게 싣고 편집·실행·파형과 로컬 설치를 어떻게 검증하는가? |
| [샘플 시점(SOC)과 제어 실행](spikes/2026-11-28-sampling-soc.md) | 조사 · 설계 결정 | 센서를 언제 샘플하고 제어를 언제 실행·반영하는가, 다른 도구는 어떻게 다루는가? |
| [아날로그 제어 기본 전환](spikes/2026-11-30-analog-control.md) | 설계 제안 | 캐리어·비교기로 스위치를 언제 구동하고, 아날로그 PI 벅을 어떻게 검증하는가? |
| [PSIM 방식 제어 주기](spikes/2026-11-30-psim-sample-rate.md) | 설계 제안 | 해석 간격, 블록별 표본과 계산 시점, 아날로그·디지털 혼용을 어떻게 정하는가? |
| [디지털 PWM 1단계](spikes/2026-12-06-digital-pwm.md) | 설계 결정 | 동기 벅의 SOC·ISR·섀도 로드와 상보 게이트는 어떤 순서로 동작하는가? |
| [3상 전압원의 초기 위상](spikes/2026-12-07-sine-phase.md) | #358 설계 검토 | 같은 주파수의 세 전원에서 초기 상태와 전환 근을 어떻게 일관되게 인증할까? |
| [회로 공통 변수와 전달함수 수식](spikes/2026-12-07-circuit-variables.md) | #364 설계 검토 | 공통 변수 수정이 소자·전달함수와 실행 스냅샷에 어떻게 반영되는가? |
| [변수 표에서 보상기 정의하기](spikes/2026-12-15-s-variables.md) | #467 화면 결정(2026-12-15) · 나안 · 8차 지원 승인 | 숫자와 s-수식을 나눠 보고 `Gc*Gf`의 계산 결과를 숫자와 변수명으로 어떻게 전환할까? |
| [연결된 서브회로](spikes/2026-12-11-subcircuit.md) | #403 설계 결정 | 정의와 사용처를 파일에 어떻게 저장하고, 실행 전에 어떻게 펼치며, 어떤 편집 연산과 단계로 넣는가? |
| [OBC 모델 사다리](spikes/2026-12-14-obc-model-ladder.md) | #717 사용 실험 | 가상 DQ PFC와 CLLC를 평균 모델과 EDF로 바꿀 때 충전 응답과 실행시간은 얼마나 달라지는가? |
| [OBC 실험에서 나온 기능 후보 7개](spikes/2026-12-14-obc-wishlist.md) | #717 후속 제안 | 어떤 작업을 다른 회로에서도 반복하며, 무엇부터 줄일까? |
| [운전점 일괄 실행과 국소 기울기](spikes/2026-12-14-batch-cases.md) | #723 설계 제안 | 원본 회로를 그대로 두고 여러 조건의 측정값과 중심차분 기울기를 한 표로 어떻게 받는가? |
| [공통 구간 뒤 분기 실행](spikes/2026-12-14-branch-runs.md) | #734 설계 제안 · 승인 대기 | 기동을 한 번만 계산하고 10 ms부터 부하별 응답을 어떻게 이어서 비교하는가? |
| [시간영역 AC Sweep](spikes/2026-12-15-ac-sweep.md) | #751 실측 · 1단계 소유자 승인(2026-12-15) | 벅의 루프 이득과 위상 여유는 PSIM과 얼마나 가까우며 CLLLC까지 한 번 훑는 데 얼마나 걸리는가? |
| [AC 스윕과 보드선도 화면 시안](spikes/2026-12-15-bode-view-mockups.md) | #765 설계 시안 · 소유자 승인(2026-12-15): 가안 | 회로 옆 탭과 스윕의 넓게 보기 중 어디에서 이득·위상과 여유를 읽을까? |
| [보드선도를 보면서 보상기 맞추기](spikes/2026-12-15-compensator-tuning-mockups.md) | #799 실측 · 소유자 승인(2026-12-15) · 가안과 최소 여유 요약 | 보드선도 탭에서 보상기 값을 어떻게 바꾸고, 교차가 여러 곳이면 어느 여유를 보여 줄까? |
| [보상기 조정 전후의 계단 응답](spikes/2026-12-15-step-response-mockups.md) | #804 실측 · 소유자 승인(2026-12-15) · 나안과 보상기 줄 | 지령과 부하가 바뀔 때 출력이 얼마나 튀고 언제 가라앉는지 어디에서 비교할까? |
| [파라미터 스윕 화면 시안](spikes/2026-12-14-sweep-mockups.md) | #735 설계 시안 · 소유자 승인(2026-12-14) · 가안 | 부하 저항을 바꿔 가며 출력 전압을 비교하고 한 조건만 회로에 어떻게 적용할까? |
| [회로도·파형 그림 내보내기와 복사](spikes/2026-12-14-image-export.md) | 설계 결정 | 회로도와 파형을 어떤 형식으로 내보내고 화면과 그리기 규칙을 어떻게 공유하는가? |
| [사람이 고친 배선 경로 저장](spikes/2026-12-13-wire-routes-design.md) | #644 설계 제안 · 소자 이동과 라벨 분할 결정 | 자동 배선을 쓰면서 원하는 분기점과 레일을 어떻게 고치고 보존할까? |
| [도면에서 배선 경로 고치기 시안](spikes/2026-12-13-route-edit-mockups.md) | #660 설계 시안 · 소유자 결정(2026-12-13): 1가·2가·3가·4가 | 꺾임 추가, 분기점·선분 이동, 새 가지 끌기와 충돌 복귀를 도면에서 어떻게 구별할까? |
| [고친 선을 자동 배선으로 돌릴 때의 화면 시안](spikes/2026-12-13-soft-yield-mockups.md) | #668 1단계 · 소유자 결정(2026-12-13) · 1가·2가 | 소자를 끌 때 어느 네트가 풀리는지, 놓은 뒤 어떻게 되돌리는지 어디에 알릴까? |
| [편집기 자리 구조 시안](spikes/2026-12-08-ui-surfaces.md) | #446 설계 결정 | 측정 신호·변수·속성과 라벨·전달함수 편집의 자리를 무엇으로 골랐는가? |
| [시뮬레이션 실행 진행 표시 시안](spikes/2026-12-08-run-progress.md) | #453 설계 결정 | 실행 단추와 진행·시간·결과를 어디에 표시하는가? |
| [소자 속성 편집 시작 자리 시안](spikes/2026-12-09-properties-edit-mockups.md) | #477 설계 시안 · 결정 대기 | 소자의 값을 고치는 편집을 소자 가까이에서 어떻게 시작하는가? |
| [값을 변수로 만들기 진입 시안](spikes/2026-12-10-extract-variable-mockups.md) | #511 설계 시안 · 소유자 결정: 다 | 값 칸 단추, 이름 입력 제안, 도면 우클릭의 조작 차이는 무엇인가? |
| [저장되는 측정의 정의와 화면 자리 시안](spikes/2026-12-09-saved-measurements.md) | #506 설계 시안 · 소유자 결정 대기 | 측정 정의는 어디에 저장하고 실행값은 화면 어디에서 읽는가? |
| [사람이 회로를 그리고 파형을 읽는 흐름](spikes/2026-12-09-ux-friction-human.md) | #493 · 실제 Host 조사 | 설치부터 벅 작성·폐루프 실행·계측·오류 복구까지 어디에서 막히는가? |
| [여러 회로를 오가며 실행하고 결과 보기](spikes/2026-12-11-multi-circuit-ux.md) | #556 관련 · 실제 Host 점검 | 회로 탭 여러 개를 번갈아 실행·이름 변경·닫기·파형 떼어 내기를 할 때 어디에서 막히거나 헷갈리는가? |
| [파형 화면 밀도 시안](spikes/2026-12-09-waveform-density-mockups.md) | #480 이미지 시안 · 결정 대기 | 파형 기능에 계속 접근하면서 플롯 공간을 어떻게 늘리는가? |
| [파형 그래프의 신호 목록 시안](spikes/2026-12-14-signal-list-mockups.md) | #716 설계 시안 · 소유자 승인(2026-12-14) · 가안 | 그래프를 보면서 여러 신호를 넣고 빼고, 행마다 축을 어떻게 바꿀까? |
| [파형 신호 목록의 서브회로 묶음 시안](spikes/2026-12-15-signal-list-grouping.md) | #748 설계 시안 · 소유자 승인(2026-12-15) | 서브회로별로 신호를 어떻게 찾고, 묶음을 접으면 어떤 신호를 한꺼번에 고를까? |
| [전달함수 1단계](spikes/2026-12-06-transfer-function.md) | 설계 결정 | 연속·이산 전달함수를 어떤 범위·적분법·시계로 넣고 무엇과 대조하는가? |
| [이상 스위치 회로의 초기조건 해](spikes/2026-12-01-initial-state.md) | 설계 제안 | 지정된 저장 상태에서 초기 전압·전류와 다이오드의 도통을 어떻게 정하는가? |
| [전력변환 해석 커널의 구성 관계와 전환 시각](spikes/2026-12-01-kernel-foundation.md) | 설계 제안 · 실측 | 공진 감쇠와 다이오드 소호를 어떻게 검증하고 새 적분법을 어느 경계에 넣는가? |
| [스위칭 사건 처리와 실행 비용](spikes/2026-12-03-switching-methods.md) | 조사 · 비용 절감 후보 | 다른 해석기는 전환 시각과 모드를 어떻게 정하며, LitzSim에서 어떤 시험 풀이를 줄일 수 있는가? |
| [모드별 축소 상태공간으로 BE 시험 풀이](spikes/2026-12-03-mode-state-space.md) | 스파이크 · 실측 | 모드 Schur 분해를 재사용할 때 전환 시각·분해 횟수·CPU는 얼마나 바뀌는가? |
| [사건 근의 스텝 비례 종료 폭](spikes/2026-12-03-event-tolerance.md) | 스파이크 · 실측 | 해석 간격에 비례한 종료 폭에서 시험 풀이와 전환 정확도는 어떻게 바뀌는가? |
| [사다리꼴 사건 비용 축소](spikes/2026-12-03-trapezoidal-event-cost.md) | 4단계 설계 · 실측 | 전환 다발 12회로에서 무엇이 시간을 쓰며, 회귀와 동일 정확도 비용을 어떻게 판정하는가? |
| [Alexander SDIRK2와 사다리꼴 비교](spikes/2026-12-03-sdirk2.md) | 스파이크 · 실측 | 공진·스위칭 정확도, 단계 모드 일관성과 CPU 비용이 기본 적분법 선택에 어떤 영향을 주는가? |
| [모드별 전파기의 같은 L3 비용](spikes/2026-12-04-propagator-comparison.md) | 스파이크 · 실측 | 행렬지수와 Padé(2,3)이 같은 L3에서 사다리꼴보다 1.5배 이상 빠른 회로가 있는가? |
| [부유 섬 게이지 몫 반증 실험](spikes/2026-12-04-gauge-quotient.md) | 스파이크 · 실측 | 어떤 0 A 라벨이 섬 경계 컷이며, 배정밀도 게이지 대표값이 동일한가? |
| [단일 좌표 사건 복원과 2차 현 하계](spikes/2026-12-04-mode-model-falsification.md) | 스파이크 · 실측 | 정현파·종속 저장·다중 권선 사건을 한 좌표에서 복원할 수 있고, 2차 현 하계가 스텝 내부 전환을 보존하는가? |
| [여러 인덕터의 컷셋과 소호](spikes/2026-12-02-inductor-cutsets.md) | 구현 계약 · 독립 수락 시험 | 직렬·병렬 권선의 저장 전류를 어떻게 보존하고 가짜 소호와 기동 전환을 가려내는가? |
| [두 권선 결합 인덕터](spikes/2026-12-02-coupled-inductor.md) | 5단계 설계 · 규격 결정 대기 | 열린 권선의 유도 전압과 정류 전환을 어떻게 검증하는가? |
| [이상 변압기와 CLLC 검증](spikes/2026-12-04-ideal-transformer.md) | #296 1단계 설계 | 무저장 두 포트의 제약과 반사 컷셋을 어떻게 풀고 CLLC를 검증하는가? |
| [이상 변압기의 양의 스텝 인증과 분해 재사용](spikes/2026-12-05-transformer-fast-path.md) | #316 1단계 설계 | 어떤 분기를 일반 스텝 인증으로 대체하고 정확 풀이를 언제 호출하는가? |
| [CLLC 0.116초 속도 계획](spikes/2026-12-06-cllc-speed-plan.md) | #316 후속 설계 · 반증 실측 | 정확 위임과 모드·사건 비용을 어느 순서로 줄이고 어디서 중단하는가? |
| [변압기 직류 모드의 저장 좌표 축약](spikes/2026-12-06-cllc-storage-pencil.md) | #316 2단계 설계 · 검증 | 원행과 같은 저장 좌표에서 양의 스텝과 최초 이탈 전 접두부를 어떻게 인증하는가? |
| [CLLC 일반 스텝과 자연 사건의 110 ms 예산](spikes/2026-12-07-cllc-hot-path.md) | #316 스파이크 · 실측 | 권선 복원, DC 인증, 자연 사건과 기동의 어떤 비용을 먼저 줄이는가? |
| [CLLC 정확 인증 비용 하한 · 분석 A](spikes/2026-12-07-cllc-cost-floor-a.md) | #316 진단 · 실측 | 정확 산술, 구간 검증과 모드별 비용으로 110 ms의 도달 가능성을 어떻게 판정하는가? |
| [CLLC 속도 하한 진단 B](spikes/2026-12-07-cllc-cost-floor-b.md) | #316 진단 · 외부 비교 · 그림자 재생 | DOPRI와 일의 양·단위 비용은 어떻게 다르며, 110 ms에 어떤 구조가 필요한가? |
| [독립 f64 사다리꼴 스파이크](spikes/2026-12-06-f64-kernel-result.md) | 실측 · 계약 판정 | 현재 정확 main과 비교해 L1·L3·비용·완주 기준을 충족하는가? |
| [유한 저항 f64 사다리꼴 DCM 부스트](spikes/2026-12-08-rsm-f64-dcm-boost.md) | 스파이크 · 실측 | 유한 저항으로 완주하면서 독립 기준해의 소호·재도통과 관측량을 보존하는가? |
| [유한 저항 f64 예제 전체와 PSIM ESR CLLC](spikes/2026-12-08-rsm-f64-examples.md) | 스파이크 · 실측 | 전체 예제의 완주·파형·속도와 PSIM 기준 ESR CLLC의 관측량은 어떤가? |
| [500 kHz 벅의 스텝과 PSIM 대조](spikes/2026-12-08-buck25-psim-step.md) | #429 재검토 · 실측 | 200 ns와 100 ns에서 같은 스텝의 PSIM 결과에 얼마나 가까우며 BE 외삽이 판정을 바꾸는가? |
| [소유자 PSIM CLLC 회로 대조](spikes/2026-12-08-psim-cllc-reference.md) | 실측 · 구성 조사 | 11 kW 개루프와 배터리 전류 폐루프의 파형·시간은 PSIM과 얼마나 가까우며 나머지 도면에 필요한 블록은 무엇인가? |
| [소유자 PSIM CLLC EDF 주파수 스텝 대조](spikes/2026-12-08-psim-cllc-edf.md) | 실측 · 구성 조사 | +100 Hz에서 충전 전류와 8차 EDF 출력은 얼마나 가까우며 비선형 EDF의 적분기 피드백을 실행할 수 있는가? |
| [샘플러가 읽는 시각의 PSIM 대조](spikes/2026-12-11-psim-sampler-read-time.md) | #545 실측 · 소유자 결정(샘플 시각) 반영 | PSIM의 ZOH는 램프·센서·이득 경유 입력을 어느 시각의 값으로 읽으며, 수정한 샘플러는 그 표본과 노드 전압에 얼마나 가까운가? |
| [CLLC 기동의 1 µs 간격 오차](spikes/2026-12-12-coarse-step-cllc.md) | #406 · PSIM 대조와 원인 분리 | 첫 공진 전류와 정류 전하는 언제 벌어지고, 재시작 길이와 사건 위치는 평균 출력을 얼마나 바꾸는가? |
| [다이오드 순방향 전압과 PSIM 대조](spikes/2026-12-12-diode-vf-psim.md) | #435 · 소자 모델 실측 | 반파·브리지·DCM 부스트에서 직렬 전압원과 소자 자체의 순방향 전압은 PSIM과 얼마나 가까운가? |
| [유한 저항 커널의 재시작 재설계](spikes/2026-12-11-restart-redesign.md) | #605 설계 결정 · 세 조사 교차 확인 | 사다리꼴 재시작의 반례는 어디서 나오며, TR-BDF2·국소 재시작·지령 선형 반영을 어떻게 나누는가? |
| [사다리꼴 구간 이력과 순간 해](spikes/2026-12-02-trapezoidal-restart.md) | 4단계 구현 계약 | 전환 직후의 미분을 어떻게 구하고 어떤 이력으로 양의 구간을 수락하는가? |
| [이상 전압 루프의 종속 저장 좌표](spikes/2026-12-03-trapezoidal-dependent-storage.md) | 구현·검증 | 반파 소호, 직렬·병렬 C의 전하와 클램프 전류를 어떻게 복원했는가? |
| [유도성 부하 브리지의 전류 분담](spikes/2026-12-02-inductive-bridge-sharing.md) | 설계 결정 · 실측 | 영교차 중첩에서 어떤 파형이 유일하고 다이오드 센서에는 무엇을 표시할까? |
| [피드백 제어](spikes/2026-11-26-feedback-control.md) | 현황 진단 · 설계 결정 | 이중루프 벅 제어에 무엇이 부족하고, 센서·샘플 갱신을 어떤 순서로 만드는가? |
| [웹 회로 편집기 아키텍처](spikes/2026-11-26-web-editor-architecture.md) | 전환 설계 | 단독 앱과 Litzio에서 편집 연산·실행·파형 화면을 어떻게 공유하는가? |
| [웹 파형 표시 스파이크](spikes/2026-11-26-web-waveform-spike.md) | 로컬 성능·정확도 측정 | 1,000만 행의 첫 표시와 입력 응답이 기준을 충족하는가? |
| [제어 블록 자동 배치 실험](spikes/2026-12-09-control-auto-arrange.md) | #157 스파이크 · 실측 | 코어가 제어 블록 좌표를 정하면 기존 배선과 도면 품질이 어떻게 달라지는가? |
| [회로도 단자 정렬과 선 펴기 실험](spikes/2026-12-09-tidy-straighten.md) | #157 스파이크 · 실측 | 소자를 조금 옮겨 배선 품질을 지키면서 꺾임을 줄일 수 있는가? |
| [AI의 CLI 사용 마찰 조사](spikes/2026-12-09-ux-friction-ai.md) | #493 사용 실험 | AI가 회로를 만들고 측정한 뒤 사람에게 넘길 때 어디서 막히는가? |
| [회로 파일 형식 AI 설문](spikes/2026-12-09-litzsim-format-ai-survey.md) | 설문 · 후속 결정 | 처음 보는 AI가 회로를 읽고 쓸 때 어떤 규약에서 막히며 무엇을 보완하는가? |
| [리치오 비서 CLI 시험](spikes/2026-11-30-assistant-cli-trial.md) | 실제 Host 검증 | 비서가 동봉 CLI로 저장 회로를 편집하고 실행 결과를 측정할 수 있는가? |
| [Litzio에서 LitzSim 사용성](spikes/2026-11-26-litzio-plugin-spike.md) | 검증 스파이크 | 실제 Host에서 편집·실행·파형 보기와 편집 지연 기준을 충족하는가? |
| [공동 회로 편집](spikes/2026-11-25-circuit-editor.md) | 설계 탐색 · GUI 선행 시제품 | 사람이 선택한 배선과 AI가 편집한 단자가 어떻게 일치하는가? |
| [논문용 회로도 품질 조사](spikes/2026-11-25-schematic-publication-audit.md) | 현황 진단 · 출판 품질 기준 | RC·벅·2상 PFC 도면에서 어떤 표기와 출력 품질을 보완해야 하는가? |
| [전력단 모델과 검증 기준](spikes/2026-11-25-converter-models.md) | 선행 실험 · 재현 기준 | PFC·CLLLC에서 무엇을 보존하고 어떤 파형을 비교하는가? |
| [네이티브 엔진과 성능](spikes/2026-11-25-native-engine.md) | 기술 후보 · 벤치마크 제안 | C++·Rust·GPU 중 어느 선택을 어떤 시험으로 판단하는가? |

C++·Qt 1차 MVP 계획, Qt 화면 비교, MVP 검증 기록과 당시 구현을 다룬 탐색 문서는 그 시기의 가정과 근거를 보존한다. 당시 소스의 보관 위치는 [Rust 재구축의 보관 위치](rebuild.md#보관-위치)에 있다. 디지털 PWM, CLLC, 공개 기준(release-criterion) 문서는 Rust 구현의 검증 기록이다.

## 현재 코드 진입점

- 회로 파일 열기와 저장은 [`circuit::open`과 `circuit::save`](../crates/litzsim-core/src/circuit/file.rs)에서 시작한다.
- 파일 내용 읽기는 [`Document::read`](../crates/litzsim-core/src/circuit/mod.rs)에서 처리한다.
- 회로 편집 연산의 종류는 [`Operation`](../crates/litzsim-core/src/circuit/edit.rs)에 정의한다.
- CLI 명령과 상주 요청은 [`file_command`와 `serve_request`](../crates/litzsim/src/commands.rs)에서 받는다.
- 기본 해석은 [`simulate`](../crates/litzsim-core/src/solver.rs)에서 [유한 저항 f64 커널](../crates/litzsim-core/src/solver/finite_switch.rs)로 들어간다. 삭제한 정확 커널의 코드는 보관 가지 `archive/exact-kernel`에 있다. 기기는 [`assemble`](../crates/litzsim-core/src/solver/assemble.rs)에서 조립한다.
- 회로도 기호의 획과 배치 좌표는 [`strokes`와 `geometry`](../crates/litzsim-core/src/layout/symbols.rs)에서 계산한다.
- 플러그인 화면은 [`Screen`](../plugin/screen.jsx)에서 시작한다.
- 회로 편집 화면은 [`Editor`](../plugin/editor.jsx)에서 구성한다.
- 플러그인 묶음은 [`package_plugin`](../xtask/src/main.rs)에서 만든다.
