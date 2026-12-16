# PI를 우클릭해 응답 지도에서 고르기

**[#819](https://github.com/litzio/litzsim/issues/819) · 이 방식이면 실제로 튜닝할까?** 쓴다면 **가안인 계단 응답 탭**을 추천한다. 같은 자리에 파형과 여유를 두고, 칸을 옮길 때마다 Kp·Ki를 입력하거나 다시 실행할 필요가 없다. 도면을 계속 봐야 한다면 [나안](#나-도면-옆에서-비교하기)을 고른다. 쓸 일이 적으면 여기서 접는다. 구현은 미승인이다.

## 가. 계단 응답 탭에서 고르기 · 추천

[도면에서 PI 우클릭 → 튜닝](../reviews/assets/819-tuning-map/menu.png) → 회로 사본에만 AC 신호를 주입한다. [계산 중](../reviews/assets/819-tuning-map/progress.png)에는 스윕 점 수와 계단 응답 완료 수를 보여 주고 중지할 수 있다. [지원하지 않는 회로](../reviews/assets/819-tuning-map/disabled.png)는 메뉴에 이유를 붙인다. [처음부터 발산](../reviews/assets/819-tuning-map/failure.png)하면 지도를 비우고 초기값 확인으로 돌려보낸다.

![부스트의 교차 주파수와 위상 여유별 응답. 2 kHz·60°에서 오버슈트 13.1%, 정착 5.85 ms](../reviews/assets/819-tuning-map/map.png)

**오버슈트를 5% 이내로 줄이면서 빨리 정착시키려면?** 전류 지령을 4 → 4.4 A로 올린 예다. 파란 실선은 후보, 회색 점선은 조정 전이다. 위에서 첫 2 ms의 피크를, 아래에서 40 ms 동안의 편차와 정착 시각을 읽는다.

1. [2 kHz·75°에 올리면](../reviews/assets/819-tuning-map/hover.png) 0%·9.52 ms다. 파형과 지표, Kp·Ki가 바로 바뀌고, 클릭해야 아래 적용 대상이 바뀐다.
2. [주변 더 보기](../reviews/assets/819-tuning-map/zoom.png)로 ±250 Hz·±5°를 다시 계산한다. **2 kHz·70°는 4.6%·7.67 ms**다. 옆의 2.25 kHz·70°는 더 빠르지만 5.8%다.
3. [회로에 적용 → 재측정](../reviews/assets/819-tuning-map/measured.png)에서 2 kHz·70°가 **1.993 kHz·69.6°**로 나왔다. 예상 이득 여유 14.4 dB는 스윕 경고가 있는 구간에서 구했다. 재측정 대역에 −180° 교차가 없어 이득 여유를 확정할 수 없다.

4 kHz 세 칸은 모두 `unmeasuredGoal`이다. 양옆 3,990.5 Hz와 5,023.8 Hz에 `weakResponse` 경고가 있어 [목표 계산](../../crates/litzsim-core/src/circuit/ac_sweep/tuning/goal.rs)이 보간을 끊었다. 해당 열의 PI와 계단 응답은 만들지 않았다.

[700 px에서 위아래로](../reviews/assets/819-tuning-map/narrow.png) · [어두운 테마](../reviews/assets/819-tuning-map/dark.png)

## 나. 도면 옆에서 비교하기

![도면의 튜닝 중 표시 옆에 같은 지도와 파형을 둔 모습](../reviews/assets/819-tuning-map/side.png)

루프를 따라가며 PI를 확인하기 쉽다. 다만 창을 1,600 px까지 넓혀도 1,440 px인 가안보다 파형 폭이 좁다. [기존 자리](../ui-rules.md)를 유지하고 가안에서 PI 이름을 눌러 도면으로 돌아가는 편이 낫다.

## 이중루프 벅에서 어느 PI를 고르나

[예제](../../examples/buck-dual-loop.litzsim)의 전류 루프를 먼저 맞추고 재측정한 뒤, 그 값을 고정해 전압 루프를 다시 잰다. 안쪽을 바꾸면 이전 바깥 지도는 폐기한다.

- [PI_I · 안쪽 전류](../reviews/assets/819-tuning-map/inner.png) — 전압 루프를 끊고 2 A로 기동한 뒤 2.2 A로 올렸다. **주기 시작 표본 사본**에서 계단 직전 평균이 2.125 A로 허용대 ±4 mA를 벗어났다. 아홉 칸 모두 미정착이라 적용을 막았다. 가운데 칸은 예상 65.0°에서 사본 재측정 64.2°였다. [표본 리플 경고](https://github.com/litzio/litzsim/issues/811)를 유지한다.
- [PI_V · 바깥 전압](../reviews/assets/819-tuning-map/outer.png) — 그래서 **원래 PI_I와 켜짐 가운데 표본**을 유지했다. 기동 램프는 보존하고 VR1을 2.5 → 1.667 Ω으로 바꿨다. 1.5 kHz·65°에서 전압 강하 288 mV, 정착 0.37 ms다. 안쪽 후보를 적용한 결과로 해석하면 안 된다.

## 우클릭으로 어디까지 갈 수 있나

‘지금 됨’은 주입 위치를 지정한 사본에서 현행 CLI로 확인한 범위다. 우클릭과 자동 주입은 모두 새 작업이다.

| 대상 | 판정 | 근거와 경계 |
| --- | --- | --- |
| 단일 루프 PI | 지금 됨 | 부스트 IS 뒤 주입으로 목표 계산, 주입 없는 사본에서 계단 해석까지 확인했다. |
| 이중 루프 바깥 | 지금 됨 | VS 뒤에서 PI_V가 후보가 됐다. 램프 지령 대신 부하 계단을 썼다. |
| 이중 루프 안쪽 | 작은 확장 | CS 뒤 주입 시 PI_V는 `bypass`, PI_I는 `feedback`이다. 바깥을 직류 지령으로 대체하는 사본이 필요하다. `dual-pos0`에서만 목표를 구했다. |
| 켜짐 가운데 표본 | 이번에 안 함 | `dual-inner`도 `feedback`이다. [듀티에 따라 바뀌는 표본 시각](../../crates/litzsim-core/src/circuit/ac_sweep/tuning.rs)이 귀환 경로다. 판정 검증 전에는 시각을 자동 변경하지 않는다. |
| 서브회로 안 PI | 작은 확장 | [사용처 경로와 편집 범위](../../crates/litzsim-core/src/circuit/ac_sweep/tuning/request.rs)를 우클릭에 연결한다. 같은 정의의 다른 사용처까지 바뀌면 `sharedEdit`으로 막는다. 자동 주입은 확인 필요. |
| 전달함수·이득 | 이번에 안 함 | [목표 계산](../../crates/litzsim-core/src/circuit/ac_sweep/tuning/goal.rs)은 전체 배율이 있을 때 교차만 지원한다. 위상 지정은 `frequencyOnly`다. |
| 다상 인터리브·DQ의 공유 PI | 이번에 안 함 | 다른 블록까지 바꾸는 편집은 `sharedEdit`이다. [계단 해석](../../crates/litzsim-core/src/circuit/step.rs)은 단일 PWM을 요구한다. 묶음 튜닝은 확인 필요. |
| 디지털 PWM | 지금 됨 · 예제 한정 | [디지털 벅](../../examples/digital-pwm-buck.litzsim) VS 뒤, 500 Hz–2 kHz에서 792.4466 Hz 측정점·100°로 PI_V를 구해 5 → 5.5 V 지령에 대한 `VC_V` 응답을 확인했다. [ISR 안 직접 주입](../../crates/litzsim-core/src/solver/control/injection.rs)은 거절한다. 다른 표본 조건은 확인 필요. |
| 가변 주파수 CLLLC | 이번에 안 함 | [계단 해석](../../crates/litzsim-core/src/circuit/step.rs)이 가변 주파수를 제외한다. 실제 주기별 평균이 필요하다. |
| 교류 지령 PFC | 이번에 안 함 | 같은 코드가 직류 목표를 요구한다. 위상별 추종 기준은 확인 필요. [계단 지령 블록](https://github.com/litzio/litzsim/issues/820)은 별도다. |

## 구현한다면

첫 조각은 **최상위 단일 PI·고정 PWM·직류 지령**으로 한정한다. 코어가 센서와 주입점을 하나로 정할 수 있는 사본에서 스윕 한 번, 3×3 목표 계산, 유효한 칸만 독립 실행한다. 새로 필요한 것은 사본 생성, 칸별 진행·중지와 결과 보관, 지도 선택이다. 원본 리비전이 바뀌면 적용을 막고, 적용할 때는 PI 편집 두 개만 한 번에 보낸다.

[보드선도와 계단 응답](../guide/editor.md#보상기-조정)의 보상기 초안·직접 입력·적용을 공유한다. 지도에서는 별도 목표 입력과 칸마다 누르는 비교 실행을 없앤다. 보드선도의 정밀 목표 입력과 재측정, 지도 없이 쓰는 계단 응답은 유지한다.

## 수치와 시안의 경계

- v0.10.0에서 `ac-sweep --inject INJ --loop`(10배당 10점, 자동 피크·정착) → `tuning-candidates` → 칸별 `tuning-preview` → 반올림 전 계수로 `step-response`(`averages: true`). 지도 두 회로는 100 kHz PWM, TR-BDF2, 100 ns, 매번 초기조건부터 40 ms 기동·40 ms 관찰, [주기 평균의 정착 판정](../guide/runs.md#계단-응답-실행). 선은 표시용으로 줄였고 지표는 CLI 값이다.
- 부스트는 48 V, 200 µH·0 A, 100 µF·100 V, 50 Ω, 초기 Kp 0.005·Ki 10, 적분 초깃값 0.5다. 스윕은 20 ms 기동 후 200 Hz–20 kHz다. 벅은 예제 초기조건, 12 ms 기동 후 안쪽 500 Hz–15 kHz, 바깥 100 Hz–10 kHz다. 전류 센서는 이득 1이다. 바깥 루프의 스윕은 부하 변경 후 운전점에서 쟀고, 계단 해석에서만 부하 변경을 6 ms에서 40 ms로 옮겼다.
- [Litzio HTTP Host](https://github.com/litzio/litzio/tree/50453add47cb05401514011da7eb458a4529c544)의 캡처용 플러그인, Edge 100%, 위 검색 줄 40 px 제외. 도면은 제어부 발췌다. 자동 주입·진행·중지·발산 안내·적용은 시연이며 스윕과 계단은 별도 사본에서 계산했다. 제품 응답 시간, 큰 회로, 외부 기준해와의 일치는 검증하지 않았다.
