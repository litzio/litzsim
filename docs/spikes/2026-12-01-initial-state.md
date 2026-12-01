# 이상 스위치 회로의 초기조건 해

2026-12-01 · 현행 분석 · [#159](https://github.com/litzio/litzsim/issues/159), [PR #160](https://github.com/litzio/litzsim/pull/160). 현행 근거는 PR의 초기 구현 `42bec13` 기준이다.

## 현행 특례 목록

| 분기 | 도입 배경과 현재 동작 | 코드 근거 |
| --- | --- | --- |
| `h=0` 전기 해와 첫 적분 | 시각 0에서 지정한 인덕터 전류와 ESR 안쪽 커패시터 전압을 보존한다. 이때 L은 전류원, C는 지정 전압과 ESR로 찍는다. 첫 양의 스텝부터 후진 오일러의 `L/h`, `h/C`가 행렬에 들어간다. | [solver.rs:1003–1024](../../crates/litzsim-core/src/solver.rs#L1003-L1024), [solver.rs:1969–1985](../../crates/litzsim-core/src/solver.rs#L1969-L1985) |
| `resolve_zero_pivot` 진단 | 0 피벗이 가지인지 노드인지에 따라 이상 전압 제약 루프, 전류 귀로 단절, 접지 없는 노드를 찾는다. 오류에 시각과 소자 ID를 담는다. 같은 함수가 기동 시 복구 후보도 반환한다. | [solver.rs:1619–1645](../../crates/litzsim-core/src/solver.rs#L1619-L1645), [solver.rs:1740–1907](../../crates/litzsim-core/src/solver.rs#L1740-L1907), [solver.rs:2034–2046](../../crates/litzsim-core/src/solver.rs#L2034-L2046) |
| 열린 인덕터 `open_inductors` | 비교기 또는 듀티 입력 PWM의 NMOS가 초기 센서 판독 전에 열려 있으면 인덕터가 연결된 노드의 전압이 뜰 수 있다. `28f8d78`은 경계를 가로지르는 L이 하나이고 초기 전류가 0일 때 전류 제약을 임시 0 V로 바꿔 노드를 고정했다. 마지막에 인덕터 전류가 0인지 검사한다. | [solver.rs:1683–1697](../../crates/litzsim-core/src/solver.rs#L1683-L1697), [solver.rs:1821–1856](../../crates/litzsim-core/src/solver.rs#L1821-L1856), [solver.rs:1969–1972](../../crates/litzsim-core/src/solver.rs#L1969-L1972) |
| 순방향 다이오드로 전환 | `42bec13`은 임시 0 V 해에서 다이오드가 순방향이면 0 V 제약을 빼고 L의 0 A 제약과 다이오드의 0 V 제약을 적용한다. 이 방식은 고립 영역에서 순방향 후보가 하나일 때만 전환할 수 있다. | [solver.rs:1649–1679](../../crates/litzsim-core/src/solver.rs#L1649-L1679) |
| 비영전류 귀로와 `tried_diodes` | `28f8d78`은 같은 유형의 고립 영역에서 L의 지정 전류가 흐를 수 있는 방향의 다이오드가 하나일 때 먼저 켜서 0 피벗을 피했다. 시도 집합은 같은 후보의 반복 선택을 막는다. | [solver.rs:1612–1644](../../crates/litzsim-core/src/solver.rs#L1612-L1644), [solver.rs:1854–1887](../../crates/litzsim-core/src/solver.rs#L1854-L1887) |
| `InitialCapacitor::ZeroCurrent`와 `SourceConflict` | `b782d0a`은 ESR 및 내부 저항이 없는 전원 직결 C의 전압 제약 중복을 처리한다. 극성을 맞춘 DC 전압이 초기 전압과 같으면 C를 0 A로 찍는다. 나머지는 충돌 진단 경로로 보낸다. 같은 경로 탐색은 유한 저항 회로의 돌입전류 경고에도 쓰인다. | [solver.rs:1450–1521](../../crates/litzsim-core/src/solver.rs#L1450-L1521), [solver.rs:1802–1815](../../crates/litzsim-core/src/solver.rs#L1802-L1815), [solver.rs:1977–1982](../../crates/litzsim-core/src/solver.rs#L1977-L1982) |
| 초기 게이트와 재풀이 | 센서 독립 게이트·저항을 먼저 설정하고, 센서 의존 출력은 첫 전기 해로 계산한다. 예정 SOC와 래치 후 SOC를 구분하고, 확정 게이트나 저항이 달라지면 같은 저장 상태에서 전기 해를 다시 푼다. 초기 행에는 확정 게이트의 전기 해를 기록한다. | [solver.rs:236–328](../../crates/litzsim-core/src/solver.rs#L236-L328), [solver.rs:392–400](../../crates/litzsim-core/src/solver.rs#L392-L400), [#152 설계의 초기화 순서](2026-11-30-psim-sample-rate.md#L94-L98) |
| 스위치 반복과 에지의 `EDGE_SETTLE` | 새로 켠 채널과 이전에 켜져 있던 다이오드가 전압원을 단락시키면 다이오드 상태를 한 번 지우고 재시도한다. 첫 에지를 포함한 스위칭 경계에서는 `0d1f84a`의 짧은 양의 스텝으로 다이오드 도통 상태를 정한 뒤, 상태량을 고정한 `h=0` 오른쪽 해로 같은 시각의 불연속을 기록한다. 탐색 결과와 스위치 상태는 다음 적분에 넘기지 않는다. | [solver.rs:452–493](../../crates/litzsim-core/src/solver.rs#L452-L493), [solver.rs:1591–1627](../../crates/litzsim-core/src/solver.rs#L1591-L1627), [solver.rs:1925–1937](../../crates/litzsim-core/src/solver.rs#L1925-L1937) |

## 공통 원인

**지정된 저장 상태는 초기값 문제의 경계조건이다. 순간 회로의 대수 방정식에는 그 상태가 어느 방향으로 변하기 시작하는지 결정할 정보가 빠져 있다.** `h=0` 스탬프에서는 L을 통하는 전압 결합이 사라지고, 이상 C가 전원과 동일 전압을 강제하면 전압 식이 겹친다. 그래서 전류가 전부 0인 고립 노드의 전압이나 겹친 전압 제약 사이의 가지 전류가 미정이다. 상태를 고정한 뒤 열린 스위치를 하나씩 가정해 조립한 행렬의 피벗만으로는 이 경우들과 실제 모순을 구분할 수 없다.

정방향 전류를 `i_D`, 애노드−캐소드 전압을 `v_D`라 하면 이상 다이오드는 `i_D ≥ 0`, `v_D ≤ 0`, `i_D·v_D = 0`을 동시에 만족한다. 둘 다 0이면 양쪽 상태가 그 순간의 식을 만족한다. 상승하는 사인 입력이 0을 지나는 브리지에서는 전원의 오른쪽 기울기와 `v_L=L·di_L/dt`, `i_C=C·dv_C/dt`가 이후 방향을 가른다. 반면 이상 전압원과 초기 전압이 다른 무저항 C의 직결에는 상태를 보존하는 유한 오른쪽 해가 없다. 같은 전압의 DC 직결 C는 전압이 오른쪽에서 일정하므로 미분식에서 전류 0이 나온다.

## 해법 후보 비교

Astra 설계 단계에서 작성

## 추천안

Astra 설계 단계에서 작성

## 수락 기준

Astra 설계 단계에서 작성
