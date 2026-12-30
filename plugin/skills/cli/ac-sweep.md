# AC 스윕과 루프 보상기 조정

아래 명령은 [SKILL.md](SKILL.md)에서 정한 `$cli`로 실행한다(예: `& $cli ac-target FILE --block PI`).

## AC 스윕

사용자가 방법을 물으면 화면 이름으로 답한다. 도면에서 PI나 신호선을 우클릭 → **AC 스윕** → 교란 위치와 식 확인 → **AC 스윕 실행** → **보드선도** 탭.

`ac-target FILE --block PI`로 교란 위치와 식을 확인하고 `ac-sweep FILE --block PI --points 21`로 잰다. `PI`는 실제 블록 ID(서브회로는 예를 들어 `X1/PI`)로 바꾼다. 신호선은 `--net NET`, 단자는 `--pin PART.PIN`을 쓴다. 실행 사본에 교란을 넣으므로 주입 블록이 없어도 되고 원본은 바뀌지 않는다. 측정점마다 실행이 남으므로 조정 중 시험은 별도 폴더의 회로 사본에서 한다. 최종 스윕은 사용자 회로에서 실행하고 `runs/<회로 이름>/sweeps/`의 표와 `sweepId`를 안내한다.

위상천이 PWM은 `--pin PWM.phase3`처럼 위상 입력(`phase`, `phase3`–`phase6`)마다 잴 수 있고 그 레그만 교란된다. 두 레그를 함께 교란하려면 공통 지령을 내보내는 단자를 `--pin`에 준다. PI가 셋째 이후 위상을 둘 이상 움직여 `ambiguousCommand`로 거절되면 전력단은 PI의 출력 단자(`--pin PI.out`)에서 잰다. 루프 이득은 귀환 신호에 AC 주입 블록 INJ를 넣고 `--inject INJ --loop`로 잰다.

화면 기본값은 전체 21점이다. CLI에서 `--points`를 생략하면 기본은 주파수 10배마다 10점이라 이득 여유가 달라질 수 있다. 화면과 값이 다르면 측정점 수와 주파수 범위부터 비교한다.

| 화면 | CLI 옵션·결과 |
| --- | --- |
| 응답 종류 | `selection.selected.kind`는 루프 이득 `loopGain`, 전력단 `plant`, 보상기 `compensator`, 출력 응답 `output`, 직접 선택 `custom` |
| 출력 · 기준 | `selection.signals`의 채널을 `--output` · `--reference`로 지정한다. 식은 `sign × output ÷ reference` |
| 교란 위치 | `selection.site`를 확인한다. 위치를 바꿀 때만 `--inject-at PART.PIN`을 쓴다. 루프 이득은 −교란 직전(`before`) ÷ 교란 직후(`after`) |
| 지령 고정 | 이중 루프 안쪽 PI는 `selection.heldCommand` 위치에서 바깥 지령을 기동 후 측정한 `operatingPoint.value`로 고정한다 |
| 시작 주파수 · 끝 주파수 · 측정점 수 | `--from-hz` · `--to-hz` · `--points`(양 끝 포함, 로그 간격) |
| 고급 설정 → 교란 피크 · 기동 대기 (ms) · 최소 정착 (ms) | `--peak` · `--warmup-s` · `--min-settle-s`. 시간은 화면 값의 1/1000을 초(s)로 입력한다. 자동 피크·자동 정착은 해당 옵션을 생략한다 |
| 정착 주기 수 · 측정 주기 수 · 동시 실행 수 | `--settle-cycles` · `--cycles` · `--jobs` |
| 0 dB 교차 · 위상 여유 · 이득 여유 | `summary`의 `gainCrossover_Hz` · `phaseMargin_deg` · `gainMargin_dB`. 안정 여유는 루프 이득에서만 읽는다 |

한 번 잰 뒤 `selection.responses`에서 원하는 식의 `output`과 `reference`를 골라 `ac-response FILE --sweep ID --output OUT --reference REF`에 넣는다. ID는 `sweepId`이고 결과는 `sweep`에 있다. 기존 주입 블록 INJ가 있을 때만 `ac-sweep FILE --inject INJ --loop`를 쓴다. 이 방식은 루프 이득 하나만 남는다.

경고는 `rows[].warnings`, 오류는 `error.code`와 `error.reason`에서 확인한다.

| 화면 경고·오류 | 코드와 대처 |
| --- | --- |
| 기준 신호 약함 | `weakReference` 기준 기본파가 없거나 너무 작다. 기준을 확인하고 조작량이 약하면 그 위치에 직접 교란한다 |
| 조작량 신호 약함 | `weakCommand` 주파수·위상 지령의 기본파가 없거나 잔차 대비 13 dB 미만이다. 피크를 바꿔 다시 잰다 |
| 연속 지령 사용 · PWM이 읽은 값과 위상이 다를 수 있음 | `continuousCommand` 연속값으로 계산했다. `sampleAt`이 가리키는 단자에서 지령을 읽는 시점을 확인한다 |
| 정착 부족 | `unsettled` 측정 앞뒤 절반의 차이가 0.2 dB 또는 2°를 넘었다. 정착 시간을 늘린다 |
| 표본 간격이 큼 | `sparseSamples` 기록 공백이 반주기 이상이다. 해석 간격을 줄인다 |
| 대역 초과 | `aboveRecommendedBand` 끝 주파수를 권장 상한(`selection.recommendedMax_Hz`) 이하로 낮춘다 |
| 한계 닿음 | `clipped` 교란 경로의 신호가 한계에 닿았다. 피크를 줄인다 |
| 응답 약함 | `weakResponse` 응답이 작거나 표본이 드물거나 앞뒤 비교가 불안정하다(1 dB 또는 5° 초과 등). 해석 간격을 줄이거나 정착·측정 주기 수를 늘린다 |
| 자동 피크를 정할 수 없습니다. | `peakRequired` 기동 대기를 늘리거나 `--peak`을 직접 지정한다 |
| 기준과 출력 사이에 교란이 있습니다. | `injectionBetween` **교란 직후를 기준으로**를 누르거나 `error.expected`를 `--reference`로 준다 |

## 루프 보상기 조정

- 센서에서 교란을 거쳐 매 PWM 주기의 고정 위치에서 한 번 읽고 상수 지령과 비교해 같은 주기의 PI와 듀티 PWM으로 이어지는 단일 경로에서, `sampledFeedback`이 있는 리플 측정은 PI 직접 입력 예상을 보정한다.
- 목표로 구하기와 켜짐·꺼짐 가운데 표본은 보정하지 않는다.
- `summary.incomplete`이면 빈 값은 교차가 없다는 뜻이 아니다. 측정 주기 수를 16 이상 짝수로 늘려 다시 측정한다.
- 실측·목표 설계·계수 직접 입력 모두 0 dB에서 약 ±3.09 × 10⁻¹⁴ dB 이내인 점은 교차로 센다. 양 끝과 단일 측정점에도 적용하며, 연속으로 닿으면 첫 점만 센다. 목표를 측정할 수 없는 경우(`unmeasuredGoal`)와 계산한 루프 응답에 교차가 없는 경우(`phaseMarginStatus: "none"`)를 구분한다.

1. `ac-sweep FILE --block PI --points 21`로 루프 이득을 측정한다. `tuning-candidates FILE --sweep ID --expect REV`에 `sweepId`와 현재 문서의 `revision`을 주고 블록 경로와 앞뒤 블록을 확인한다.
2. PI는 `tuning-preview FILE --sweep ID --expect REV --block PI --frequency-hz 120`으로 가능한 위상 여유 범위를 먼저 확인한다. 목표가 범위 안이면 `--phase-margin-deg 94 --only summary,warnings,advisory,advisoryMessage,ops,in`을 더한다. 이득과 전체 배율이 있는 전달함수는 주파수만 지정한다.
3. 결과는 추정값이다. 최소 여유와 경고·안내, 편집 대상을 검토한다. 적용할 때는 반환된 `ops` 배열을 파일에 저장해 `apply FILE --expect REV --ops OPS.json`에 넘긴다. 응답의 `in`이 정의 이름이면 `--in NAME`을 붙인다. 같은 조건으로 다시 측정해 목표를 확인한다.
