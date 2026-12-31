# AC 스윕과 루프 보상기 조정

[SKILL.md](SKILL.md)의 `$cli`를 쓴다.

## AC 스윕

**응답 → 보드선도**에서 바로 측정할 수 있다. CLI는 `ac-target FILE --block PI`로 위치와 식을 확인하고 `ac-sweep FILE --block PI`로 시작한다. 사용처 경로를 포함한 실제 보상기 ID를 쓴다. 신호선은 `--net NET`, 단자는 `--pin PART.PIN`으로 선택한다. 기존 주입 블록에는 `--inject INJ --loop`를 쓴다. 회로 종료 시각까지 기동하고 정착 후 고주파와 저주파를 차례로 측정하고 교차점을 확인한다. `operatingPointChange`이면 `error.targetId`와 `error.actual`(초)을 확인해 변경 후 정착할 수 있게 종료 시각을 늘린다. 수식 안의 시간 변화는 따로 확인한다. 점별 파형은 저장하지 않는다.

- 루프 이득은 −주입 전단 ÷ 주입 후단이다. 측정 위치는 `selection.site`에 있다. 변경할 때만 `--inject-at PART.PIN`을 준다. 전력단이 목적이면 처음부터 `--output OUT --reference REF`로 요청한다. PWM에 바로 넣으면 갱신 때 읽어 유지한 지령으로 계산한다.
- 기본 21점이다. 필요하면 `--from-hz`, `--to-hz`, `--points`, `--peak`, `--jobs`를 정한다. `peakRequired`이면 신호 단위의 양수를 지정한다.
- `blocked`이면 `reasons`와 `operating`을 확인한다. `periodic`은 `operating.loads`의 후보를 보고 `--fix-load RLOAD.r=5`처럼 고정한다. 변동이 있는 채로 측정하려면 `--measure-periodic`을 주고 그 조건을 보고한다. `limit`이면 한계에 닿은 블록을 확인한다.
- `summary`의 위상·이득 여유 상태를 따로 읽는다. `confirmed`만 단일 주파수로 보고하고 `range`는 해당 교차의 `range_Hz`를 함께 쓴다. `estimated`나 `unchecked`를 확정값으로 읽지 않는다. `unsettled`, `amplitude`, `weakCommand`를 숨기지 않는다. `gridSensitivity`이면 해석 간격에 따라 달라질 수 있다.
- `runs FILE --sweeps`에서 최근 측정을 찾는다. `selection.responses`의 식은 `ac-response FILE --sweep ID --output OUT --reference REF`로 다시 본다. `injectionBetween`이면 `error.expected`의 주입 후단 신호를 분모로 쓴다. 바뀐 응답에 이유가 붙으면 그 응답을 지정해 다시 측정한다.

## 루프 보상기 조정

- 센서에서 AC 주입 블록을 거쳐 매 PWM 주기의 고정 위치에서 한 번 읽고 상수 지령과 비교해 같은 주기의 PI와 듀티 PWM으로 이어지는 단일 경로에서, `sampledFeedback`이 있는 리플 측정은 PI 직접 입력 예상을 보정한다.
- 목표로 구하기와 켜짐·꺼짐 가운데 표본은 보정하지 않는다.
- `summary.incomplete`이면 전체 최소 여유를 확정할 수 없다. 측정 범위와 주입 크기를 검토한다. `unmeasuredGoal`이면 목표 지점을 측정할 수 없고, `phaseMarginStatus`가 `none`이면 탐색한 범위에서 교차가 없다.

1. 조정할 회로에서 루프 이득을 측정한다. `tuning-candidates FILE --sweep ID --expect REV`에 `sweepId`와 현재 문서의 `revision`을 주고 블록 경로와 앞뒤 블록을 확인한다.
2. PI는 `tuning-preview FILE --sweep ID --expect REV --block PI --frequency-hz 120`으로 가능한 위상 여유 범위를 먼저 확인한다. 목표가 범위 안이면 `--phase-margin-deg 94 --only summary,warnings,advisory,advisoryMessage,ops,in`을 더한다. 이득과 전체 배율이 있는 전달함수는 주파수만 지정한다.
3. `summary.basis`가 `estimated`인 예상 여유와 경고·편집 대상을 검토하고 `ops` 배열을 저장한다. 측정 뒤 편집 대상과 리비전을 확인하고 `apply FILE --expect REV --ops OPS.json`으로 적용한다. `in`이 정의 이름이면 `--in NAME`을 붙인다. 적용 후 같은 조건으로 다시 측정한다.
