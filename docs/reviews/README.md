# 검증과 검토 기록

특정 시점의 코드로 측정하고 검토한 결과의 목록이다. 수치는 문서에 적힌 커밋과 조건에서만 유효하다. 해석기를 바꿀 때 따르는 절차는 [해석기 회귀 검증](release-criterion/README.md)이다. 새 기록은 이 표에 한 줄을 더한다.

Qt 화면 비교와 MVP 검증 기록은 C++·Qt 1차 MVP의 기록이고 당시 소스는 [보관 위치](../rebuild.md#보관-위치)에 있다. 나머지는 Rust 구현의 기록이다.

| 문서 | 성격 | 여기서 답하는 질문 |
| --- | --- | --- |
| [리치오와 LitzSim 화면 검토](desktop-shell.md) | 보관 · Qt 화면 비교 | 탐색기·탭·글꼴·아이콘을 실제 렌더링에서 어떻게 계승했는가? |
| [MVP 검증 기록](pfc-validation.md) | 보관 · 검증 기준값 | 해석해, 스위칭·평균 비교, 대용량 파형 성능은 어떤 조건에서 측정했는가? |
| [이중루프 벅 검증 기록](buck-dual-loop.md) | Rust · 수치·Host 검증 | 소프트스타트와 CCM 부하 계단에서 이중루프 벅이 사전 합격 기준을 충족하는가? |
| [2상 토템폴 PFC 전류·전압 제어](totem-pole-current-control.md) | Rust · 검증 기록 | 영교차 전류 인계와 50% → 100% 부하 계단에서 추종 오차·역률·링크 편차와 정착 시간은 얼마인가? |
| [대표 회로의 연속해 기준](reference-solver.md) | Rust · 시험 기준 | 브리지 PFC의 THD·역률·리플과 결합 권선·CLLC의 전류·ZVS·충전 전력을 어떤 독립해와 비교하는가? |
| [엔진 기준 회로 검증 기록](engine-benchmarks.md) | Rust · 독립 기준해·감사 | 공진 진폭과 소호 시각은 독립해에서 얼마나 벗어나며 예제 감사값은 어떻게 분포하는가? |
| [사다리꼴 공개 기준 재측정](release-criterion-result-2026-12-04.md) | 실측 · 공개 판정 | 현재 main이 같은 정확도의 시간 한도와 안전·외부 속도 기준을 충족하는가? |
| [v6 사다리꼴 공개 기준 판정](release-criterion-v6-result.md) | 실측 · v6 공개 | v6의 대표 회로가 사전 등록한 공개 조건과 파형 회귀를 통과했는가? |
| [대표 회로 실행 안정성 점검](stability-audit.md) | Rust · 실행 감사 | 기본 예제와 흔한 변형은 두 적분법과 두 간격에서 어디까지 실행되는가? |
| [PLECS와 대표 회로 비교](plecs-comparison.md) | Rust · 외부 해석기 실측 | 같은 회로의 파형·전환·실행시간은 PLECS와 얼마나 다른가? |
| [등록 CLLC의 PLECS 검증](cllc-validation.md) | Rust · 외부 검증 | 등록 이상 회로의 기준해 확보 결과와 Coss 1 Ω ESR 변형의 L3·동일 정확도 실행시간은 무엇인가? |
| [디지털 PWM 1단계 검증](digital-pwm-validation.md) | Rust · 사건 시험·외부 검증 | 손 계산 시각표와 PLECS 대조에서 SOC·ISR·로드·데드타임과 동기 벅 L3가 합격선을 충족하는가? |
| [연속 전달함수 검증](transfer-function-validation.md) | Rust · 해석해·외부 검증 | 연속 전달함수가 해석해 판정선과 PLECS 연속 보상기 벅 L3를 충족하고 기존 회로를 바꾸지 않는가? |
| [NOT 게이트 검증](not-gate-validation.md) | Rust · 시험·외부 검증 | NOT 게이트가 PLECS 진리값을 따르고 반전 게이트를 같은 경계에서 전환하며 기존 회로를 바꾸지 않는가? |
| [AND·OR·XOR 게이트 검증](logic-gate-validation.md) | Rust · 시험 | 논리 블록이 입력이 바뀌는 시각에 게이트를 전환하고, 통과 논리를 끼워도 기존 회로의 파형이 같은가? |
| [저듀티 동기 벅 정류 모드 인증 실패](low-duty-sync-buck.md) | Rust · 원인·수정·외부 검증 | 0.1→0.9 램프 동기 벅이 35 µs에서 왜 멈췄고, 수정 후 L1과 PLECS L3를 충족하는가? |
| [PLECS 예제 기반 대표 회로 조사](plecs-demo-baseline.md) | 외부 기준선 · 제안 및 시범 | 어떤 설치 예제를 대표 회로로 삼고 같은 이상 부스트 회로를 두 도구에서 어떻게 비교하는가? |
| [위상천이 PWM 레그 수 검증](phase-shift-legs-validation.md) | Rust · 구간 시험·식 대조 | 레그 2~6개의 게이트 구간이 위상 규칙을 따르고, 네 레그로 구동한 이중 능동 브리지의 직류 전류가 식과 맞으며 기존 회로를 바꾸지 않는가? |
| [단일단 OBC 직류·개루프·PI 루프 PSIM 대조](obc-single-stage-psim.md) | 외부 검증 · 기준 초과 | 직류와 교류 개루프·PI 루프에서 두 도구는 독립 해에 얼마나 가깝고 게이트 시각 차이가 피크에 얼마나 영향을 주는가? |
