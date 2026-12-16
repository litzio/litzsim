# 도면에서 시작하는 AC 스윕

**[#833](https://github.com/litzio/litzsim/issues/833) · 이 화면으로 구현할지 결정해 주세요.** [왼쪽 설정과 보드선도 탭](2026-12-15-bode-view-mockups.md)을 유지하고, 도면의 세 표시와 식을 함께 바꾸는 안을 추천한다. 두 그림에서 **교란은 INJ에 그대로** 있다. 전력단을 누르면 출력은 전압계로, 기준은 듀티 선으로 옮겨 간다. 구현은 승인 전이다.

![폐루프 벅의 루프 이득. INJ 양쪽에서 교란 직전과 직후를 읽는다](../reviews/assets/833-ac-sweep/loop.png)

![같은 교란으로 전력단 선택. VC 출력 전압을 PI가 내보낸 듀티로 나눈다](../reviews/assets/833-ac-sweep/plant.png)

## 시작과 전환

[PI 우클릭](../reviews/assets/833-ac-sweep/menu.png) → **AC 스윕** → [식과 위치 확인](../reviews/assets/833-ac-sweep/setup.png) → [실행](../reviews/assets/833-ac-sweep/progress.png). [튜닝](2026-12-16-tuning-map-mockups.md)과 나란히 두고 선택한 PI는 파란 테두리로 표시한다. 교란은 자주색 +∿, 출력은 파랑, 기준은 초록이다. 표시나 식을 누르면 바꿀 수 있다. 기존 주입 블록은 그 자리에서 쓰고 새 주입과 기록 변경은 실행 사본에만 남긴다.

| 선택 | 화면에서 읽는 식 |
| --- | --- |
| PI 기본 · 루프 이득 | −교란 직전 ÷ 교란 직후. 이때만 교차와 안정 여유를 보인다. |
| 전력단 | 출력 전압(V) ÷ 듀티(0–1). 듀티를 %로 읽으면 같은 응답의 이득은 40 dB 작아진다. |
| [보상기](../reviews/assets/833-ac-sweep/comp.png) | 듀티(0–1) ÷ 전압 오차(V) |
| 직접 선택 | 도면에서 [출력으로 L1](../reviews/assets/833-ac-sweep/pick.png), [기준으로 PI 출력](../reviews/assets/833-ac-sweep/pickref.png)을 차례로 누른다. [전류 ÷ 듀티](../reviews/assets/833-ac-sweep/custom2.png)에서 △ 두 곳은 실제 응답 약함 경고다. |

[700 px에서 위아래로](../reviews/assets/833-ac-sweep/narrow.png) · [어두운 테마](../reviews/assets/833-ac-sweep/dark.png)

## 다른 벅에서는

- **개루프** · [CMD → CMP1 우클릭](../reviews/assets/833-ac-sweep/openmenu.png)으로 [출력 응답](../reviews/assets/833-ac-sweep/open.png)을 연다. 출력 전압계를 우선하고 여럿이면 선택을 표시해 확인받는다. [출력 목록](../reviews/assets/833-ac-sweep/outputs.png)이나 도면에서 L1 전류로 바꾼다. 기준은 교란을 더한 뒤의 듀티다.
- **이중 루프** · 떨어진 라벨 쌍에 점선을 두르고 **센서 출력에서 첫 라벨로 가는 짧은 선**에 교란을 붙인다. [안쪽 PI_I](../reviews/assets/833-ac-sweep/inner.png)는 CS → iL, 기준은 같은 iL의 ZOH_I 쪽이다. 제한기 뒤 I_REF → ERR_I를 고정하고 [값은 기동 뒤](../reviews/assets/833-ac-sweep/inner-result.png)에만 보인다. [바깥 PI_V](../reviews/assets/833-ac-sweep/outer.png)는 VS → vout에 넣고 안쪽 루프를 유지한다. [전력단](../reviews/assets/833-ac-sweep/outer-plant.png)은 C1 전압(V) ÷ 전류 지령(A)이다.
- **차단과 경고** · [전력선](../reviews/assets/833-ac-sweep/disabled.png)에서는 이유를 붙여 막는다. [기준과 출력 사이에 교란](../reviews/assets/833-ac-sweep/blocked.png)이 끼면 직후 신호를 제안한다. 귀환 쪽 교란을 유지하다 [기준이 약한 점](../reviews/assets/833-ac-sweep/weak.png)에서만 [듀티에 직접 넣고 다시 측정](../reviews/assets/833-ac-sweep/direct.png)하도록 안내한다. **1 kHz의 기준 약함은 표시 예시**다. [#834](https://github.com/litzio/litzsim/issues/834)의 신뢰 범위나 판정선은 정하지 않았다.

## 구현한다면

1. **도면 표시와 클릭 선택**부터 만든다. 코어가 사용처·단자·방향과 라벨 양끝을 반환하고 클릭한 신호의 기록을 사본에서 자동으로 켠다. 기록을 켜러 속성에 다녀오는 단계를 없앤다.
2. **우클릭과 사본 생성**을 연결한다. 튜닝과 PI 탐색·지령 고정을 공유하고 신호선 분할, 기존 주입 재사용, 전력단을 지나는 경로 판정을 추가한다. 전기 단자를 제외하는 `signal_flow`만으로는 부족하다. 블록 배치 안내와 첫 측정 종류 선택을 없앤다.
3. **범위와 측정점 N개**를 받는다. 코어가 양 끝을 포함해 로그 간격으로 놓고 가장 느린 표본·갱신·스위칭 주파수의 1/10을 권장 상한으로 준다. 10배당 점 수 입력을 없애고 피크·시작 시각·정착은 자동으로 두고 고급 설정에서 바꾼다.
4. **한 실행의 여러 응답**을 보관한다. 코어가 신호별 복소 성분과 품질을 저장하고 요청한 쌍별로 정착 재측정·경고·여유를 판정한다. 조작량의 종류와 단위도 돌려준다. 기록한 쌍을 바꿀 때 재실행을 없앤다. 교란 위치나 필요한 기록이 바뀌면 다시 잰다.

## 실측 범위

`a5bbbc0` Release의 `schematic`과 `ac-sweep FILE --inject ID --jobs 2`를 예제 사본에 썼다. 100 Hz부터 21점, 측정 8주기다. **현행 CLI는 한 쌍으로만 정착을 판정한다.** 같은 주입 조건에서 `--loop`와 `--output Y --input U`를 쌍마다 따로 실행했다. 시안은 16개 결과를 전환한다.

| 사본 | 주입과 조건 |
| --- | --- |
| [폐루프](../../examples/buck-ac-sweep.litzsim) | INJ, 1 kHz까지 10배당 20점, 10 ms 기동, 자동 피크·정착. L1 전류 기록 추가. 직접 주입 장면은 PI → DUTY → PWM, 피크 0.005, INJ 통과. |
| [개루프](../../examples/buck-analog-open-loop.litzsim) | CMD.out → INJ.in, INJ.out → CMP1.plus. 10 kHz까지 10배당 10점, 피크 0.01, 기동·최소 정착 각 5 ms. |
| [이중 루프](../../examples/buck-dual-loop.litzsim) | `tuning-map FILE --block PI_I` 또는 `PI_V`에 `--copies`를 붙인 스윕 사본. TuneAc1, PI·오차 출력 기록, 10 kHz까지 10배당 10점, 12 ms 기동, 자동 피크·정착. |

[리치오 HTTP Host](https://github.com/litzio/litzio/tree/52100927042b67e794a0420ba80a0617f5654bfd) 캡처용 플러그인, Edge 159, 100%, 1540×930·1800×930·700×1010 CSS px에서 위 검색 줄 40 px 제외. 탭 분할은 플러그인 안에서 그렸다. 진행과 중지는 재생 시안이다. 실제 동시 측정·자동 판정·속도·외부 기준해와의 일치는 확인하지 않았다.
