# LitzSim CLI

CLI 명령과 상주 요청으로 회로를 편집하고 해석하는 방법을 안내합니다. PowerShell 7에서 저장소 루트를 열고 [CLI 빌드와 빠른 시작](../../README.md#cli-빌드와-빠른-시작)의 `$cli`와 두 함수를 먼저 준비하세요. 각 코드 블록은 한 번에 실행합니다. `Invoke-LitzSim`은 명령이 실패하면 블록을 중단합니다. 다시 실습할 때는 새 출력 이름을 쓰세요.

## 첫 전기 해의 경고

`run`과 완료된 실행 상태의 `warnings`에서 `partIds`와 `message`를 확인하세요. 편집기에도 같은 실행의 경고가 표시됩니다.

- `temporaryDrive`는 0초에 잠시 끈 구동이 첫 표본이나 제어 판정에 영향을 줄 수 있다는 뜻입니다. `obc-switch`의 경우 `X1/FastL` 스위치와 `X1/FastHcmd` 비교기를 확인하세요. [초기 지령](control.md#첫-전기-해와-첫-표본)을 정하거나 첫 측정을 늦춰 비교하세요.
- `firstSampleConflict`는 전원과 저장 상태의 충돌로 첫 표본이 계산 폭에 따라 달라진다는 뜻입니다. 같은 소자가 0초에 실제로도 뛰면 `sourceStorageConflict`에 두 영향을 함께 표시합니다. 이후의 상태 점프와 실제 0 나눗셈은 별도로 확인하세요.

## CLI로 회로 편집하기

[CLI 빌드와 편집 예제](../../README.md#cli-빌드와-빠른-시작)를 참고합니다.

`litzsim --help`는 명령 목록을, `litzsim COMMAND --help`는 각 명령의 사용법을 출력합니다. `litzsim apply --schema`의 JSON 응답에서 `schema`는 코어 편집 타입에서 생성한 JSON Schema입니다. `schema.examples`의 각 항목은 `--ops`에 넘길 JSON 배열 한 개입니다. 예제의 소자 ID와 좌표는 대상 회로의 `inspect`와 `layout` 결과에 맞춥니다.

- `litzsim parts`는 전체 소자 종류를 `parts` 배열로 반환합니다. `litzsim parts sine`처럼 정확한 종류를 지정하면 한 항목을 `part`로 반환합니다. `idPrefix`는 새 소자의 ID 접두어입니다. `pins`는 이름과 종류, 조건부 단자의 활성화 조건을 담습니다. `sin.in`(`rad`)이나 `phaseShiftPwm.phase`(`deg`)처럼 단위가 정해진 신호 단자에는 `unit`이 있고, 없으면 정해진 단위가 없는 신호입니다. 새 소자의 `parameters`는 `defaultParameters`에서 시작할 수 있습니다. 조회 응답의 `parameters`는 각 파라미터의 단위, 기본값, 알려진 선택지를 설명합니다. `auxiliary: true`는 DCR·ESR·내부 저항·온저항·순방향 전압·초기값·위상처럼 화면에서 지우면 기본값으로 채우는 보조 값입니다. 이 표시가 없으면 화면이 자동으로 채우지 않습니다. `soc`와 `sampleClock`의 `fields`는 고정 시계의 주파수·위상과 PWM 위치를 같은 형식으로 설명합니다.
- `parts`의 `recordable`은 기본 설정에서 `record`로 켤 수 있는 항목이며, `alwaysRecorded`는 설정 없이 기록되는 항목입니다. 사인 전압원은 `thetaOutput`을 켰을 때의 항목을 `recordableWithTheta`에 표시합니다. 사인 전압원·클라크 변환·`atan2`의 `outputRecording`은 `record.output`으로 기록하는 채널의 이름과 단위, 조건부 채널의 활성화 조건을 담습니다. `measurement`는 계기의 기준 단자를, `recordingPolarity`의 두 단자는 선택 기록의 양의 전압 기준과 전류 방향을 나타냅니다. `nmos`와 `diode`의 `kernelModels.finite`는 유한 저항 모델을 설명합니다.
- `parts voltageProbe`의 `recordingCases`에서 연결별 기록을 확인합니다. 전기 넷의 채널은 `<ID>_V`(V)입니다. 신호 넷의 채널은 `<ID>`이고 단위는 기본 `1`, 직접 구동하는 출력이 `atan2.out` 또는 `sine.theta`이면 `rad`입니다. 실행에서 사용된 이름과 단위는 `run`의 `channels`에서 확인합니다.
- `litzsim functions`는 수식에 쓸 수 있는 함수를 `functions`, 상수를 `constants` 배열로 반환합니다. 각 항목에는 이름 `name`, 쓸 수 있는 곳 `contexts`, 영문 설명 `description`이 있고, 함수에는 별칭 `aliases`, 표기 `signature`, 인자 수 `minArguments`·`maxArguments`(상한 없음은 `null`)가 더 있습니다. `contexts`의 `numeric`은 숫자식(숫자 파라미터·숫자 변수·수식 블록), `sExpression`은 s-수식(변수와 전달함수 식), `limit`은 [PI·Type II·적분기·리미터의 한계](file-format.md#제한-없는-한계)에 단독으로 적는 `inf`입니다. `s`와 `tf`는 s-수식에서만 씁니다. s-수식 안에서도 함수의 인자에는 `s`를 쓸 수 없습니다. 목록은 계산기가 쓰는 표에서 만듭니다.
- `parts transferFunction`의 새 소자는 `defaultParameters.expression`으로 시작합니다. `numerator`와 `denominator`의 조회 기본값은 `null`이며 `usedWhen`에 계수 쌍이 수식의 대체 입력임을 표시합니다.
- `inspect`는 회로 문서, 정규화한 문서의 `revision`, 읽은 파일 바이트의 `diskRevision`, 단자별 네트와 격자 좌표, 계기 기준 방향을 반환합니다. 미접속 단자는 `missingPins`에서 확인할 수 있습니다. 같은 숫자 변수의 표기(`1000`, `1000.0`)는 문서 revision에 같은 값으로 반영됩니다.
- CLI와 상주 모드의 `inspect`는 이전 버전을 열어 변환했을 때만 `upgradedFromVersion`에 원본 버전 번호를 반환합니다. 조회는 파일을 그대로 두고, 저장하면 현재 규격으로 갱신합니다.
- 실행 전에 `litzsim inspect examples/pfc.litzsim --json --only stepGuidance`로 [권장 해석 간격](#해석-간격-안내)을 확인할 수 있습니다. 상주 모드에서는 `{"op":"inspect","file":"examples/pfc.litzsim","only":"stepGuidance"}`를 보냅니다. `file` 대신 편집 중인 `document`도 받습니다.
- `pinNets`는 저장된 네트 ID를, `resolvedPinNets`는 라벨 병합을 적용한 대표 네트 ID를 단자별로 반환합니다. 양쪽 모두 미접속 단자는 `null`입니다. `examples/clllc-current-loop.litzsim`에서 `PWM.gateB`와 `QAh.g`의 저장 ID는 각각 `B`, `B_switch`이고, 두 단자의 대표 ID는 모두 `B`입니다. `transformerConventions`는 이상 변압기 ID별로 `parts idealTransformer`와 같은 권선 규약을 반환합니다. `turnsRatio`가 0.9이면 v₁ = 0.9·v₂이고 점 단자는 `p1`, `p2`입니다.
- `litzsim inspect examples/clllc-current-loop.litzsim --json --only signalFlow`는 신호 출력 `from`, 그 출력을 받는 입력 배열 `to`, 라벨 병합 후 대표 넷 `net`을 반환합니다. 센서 출력, 스위치 게이트 입력과 신호 넷의 노드 전압계도 추적할 수 있습니다. 받는 입력이 없는 출력은 `to: []`, 미접속 출력의 `net`은 `null`입니다. 구동원이 없는 입력으로 들어오는 연결 항목은 없습니다. 블록의 종류는 `document.parts`에서 확인하고, `litzsim parts TYPE`의 단자와 파라미터 및 [제어 블록 설명](control.md)으로 블록의 동작을 확인합니다.
- 오류의 `validTerminals`는 대상 소자에서 현재 쓸 수 있는 단자명입니다. 대상 소자를 찾지 못하면 `validPartIds`를, 알 수 없는 종류에는 `validPartTypes`를 반환합니다. 기록 설정이 허용되지 않는 경우 `recordable`과 `alwaysRecorded`를 확인합니다. 전압계의 경우 각각 빈 배열과 `"voltage"`입니다. 노드 전압계는 연결에서 확인한 기록 채널의 이름과 단위를 `alwaysRecordedChannel`에 반환합니다. `measure`에서 채널을 찾지 못하면 `channel`과 `availableChannels`를 반환합니다.
- `inspect`와 `layout`은 같은 `revision`에서 `variables`(변수별 원본 `source`, 종류 `kind`, 정렬된 직접 사용처 `uses`), `resolvedParameters`(소자 ID별 숫자 및 숫자 배열, 제한 없는 한계는 문자열 `"inf"`·`"-inf"`, 고정 주파수로 읽는 샘플러의 `soc`는 두 숫자를 계산한 객체), `transferFunctions`(전달함수 원본·표시용 구문·계산된 분자와 분모·차수 `order`·직접 전달 여부 `directFeedthrough`)를 반환합니다. 사용처는 JSON Pointer입니다. `apply.layout`에서도 같은 결과를 받습니다.
- [필터와 보상기](control.md#필터와-보상기)도 `transferFunctions`에 나옵니다. `source`는 입력한 파라미터이고 `syntax`는 빈 객체입니다. `numerator`와 `denominator`는 s의 내림차순입니다. Type II는 출력 제한이 작동하지 않을 때의 식을 표시합니다. 예를 들어 `{"op":"add","type":"lowPassFilter","grid":[0,0]}`로 첫 필터를 놓고 `{"op":"setParameter","id":"LPF1","key":"frequency_Hz","value":"f_sw/2"}`로 바꿉니다. `f_sw`는 미리 정의합니다. [종류별 필드](file-format.md#제어-소자)는 `litzsim parts TYPE`으로 확인할 수 있습니다.
- 숫자 변수(`number`)에는 SI 계산값 `value`가 있습니다. s-수식 변수(`transfer`)에는 `value`가 없고 분모 최고차항을 1로 맞춘 내림차순 `numerator`·`denominator`, 분모 차수 `order`, `syntax`가 있습니다. [벅 예제](../../examples/buck-s-variables.litzsim)의 `Gc`는 `[0.02,50]`과 `[1,0]`으로 표시됩니다. `{"op":"setVariable","name":"Gc","value":"Kp + Ki/s"}`와 `{"op":"setParameter","id":"TF1","key":"expression","value":"Gc*Gf"}`처럼 원식을 전달합니다.
- 전달함수 창의 **계수**는 CLI의 `numerator`·`denominator` 배열에, **s-수식**은 `expression`에 대응합니다. 전달함수의 `syntax`는 원본 수식당 노드 배열 한 개를 반환합니다. 계수 입력에서는 계수마다 노드 배열을 하나씩 반환합니다. 마지막 노드가 식의 루트이고 `left`, `right`, `operand`와 `arguments` 배열의 원소는 앞 노드의 0부터 시작하는 인덱스입니다. 노드 종류(`kind`)는 `number`(`literal`, 접미사와 단위 포함), `name`(`name`), `pi`, `s`, `negate`, `binary`(`operator`, `**`는 `^`로 표시), `call`(원본 함수명 `name`과 순서대로 나열한 `arguments`)입니다. `sqrt`도 `call`로 반환합니다. `tf` 노드의 `numerator`와 `denominator`는 각 계수의 노드 인덱스 배열입니다. 변수 참조는 `name`으로 남습니다.
- `apply`에서 `{"op":"setVariable","name":"f_c","value":"2k"}`로 변수 정의를 생성·교체하고 `{"op":"removeVariable","name":"f_c"}`로 삭제합니다. 숫자 파라미터는 `setParameter`에 JSON number 또는 수식 문자열로 전달합니다. 고정 주파수 샘플러는 `key`에 `soc.frequency_Hz` 또는 `soc.phase_deg`를 지정하면 해당 값만 바뀝니다. 이름을 바꿀 때는 `{"op":"renameVariable","name":"f_c","newName":"corner"}`를 씁니다. 같은 범위에서 이 변수를 쓰는 소자 값, 다른 변수의 식, 전달함수의 식과 계수, 수식 블록에서 이름만 바뀝니다. 배치가 끝나도 사용처가 남으면 `inUse`와 `uses`를 반환합니다. Receipt의 `changedVariables`는 추가·변경·삭제된 변수명이고, `affectedParts`에는 계산 파라미터가 바뀌거나 바뀐 변수를 직접 또는 간접 참조하는 기존 소자 ID가 들어갑니다.
- `litzsim preview FILE --expect REV --ops OPS.json`은 `setVariable`, `setParameter`, 두 간격의 `setSimulation` 초안을 검사합니다. 성공 응답의 `revision`과 `simulationRevision`은 입력 회로를 가리키고, 변수·파라미터·전달함수 투영과 `resolvedSimulation`은 후보에서 계산합니다. 파일에 쓰지는 않습니다. 수식 오류는 `reason`, `path`와 순환 참조의 `chain`을 반환합니다. 위치를 알 수 있는 수식 오류에는 `expression`도 옵니다. [수식 오류 위치](#수식-오류-위치)를 참고하세요.
- `apply`와 파일을 읽는 명령은 단일 물리 단위가 있는 소자 파라미터에 다른 단위를 붙인 숫자 하나를 거절합니다. 예를 들어 `capacitance_F`는 `47uF`를 받고 `47kHz`를 거절합니다. 오류는 소자 ID, 파라미터 키, 입력한 단위와 필요한 단위를 알려 줍니다. 자세한 입력 방식은 [변수와 수식](file-format.md#변수와-수식)을 참고하세요.
- `apply`, `undo`, `redo`는 문서와 receipt를 반환하고 파일을 교체합니다. receipt는 작업 전후 revision, 생성·수정·삭제된 소자 ID, 변경된 네트별 전후 단자 목록, 이 작업으로 두 단자가 새로 같은 해석 노드가 된 전압원(직류·사인·신호 입력 전압원) ID 목록 `shortedSources`, 이름을 바꾼 소자의 `{이전 ID: 새 ID}` 객체 `renamed`를 담습니다. 이름을 바꾼 소자는 생성·삭제 목록에 넣지 않습니다. `undo`와 `redo` receipt의 `renamed`는 비어 있으며 복원한 이름은 생성·삭제로 나타납니다. 실패하면 JSON 오류와 0이 아닌 종료 코드를 반환합니다.
  한 배치에서 소자를 삭제한 뒤 다른 소자가 그 ID를 사용해도, 처음 소자의 ID는 `deleted`에 기록됩니다.
- 배치 연산 오류에는 1부터 시작하는 연산 번호(`operation`)와 대상 ID가 들어갑니다. 예를 들어 적분기의 `min`과 `max`가 같으면 `limitMode`를 `wrap`으로 바꾼 연산 번호를 표시합니다.
- 위상천이 PWM의 최대 주파수가 최소 주파수보다 작으면 오류 위치는 최대 주파수를 가리킵니다. 데드타임이 최단 주기의 절반 이상이면 데드타임을 가리킵니다.
  - 두 값 중 하나라도 직접 정한 편집이 있으면 정의 가져오기보다 그 편집을 먼저 지목합니다. 블록 변수로 값을 바꾼 경우도 포함하며, 해당 편집이 여러 개면 마지막 번호를 표시합니다.
  - 표시된 번호가 반드시 조건을 깨뜨린 편집을 뜻하지는 않습니다. 최소 주파수와 최대 주파수, 또는 최대 주파수와 데드타임을 함께 확인하세요.
- `undo`는 현재 문서와 스냅샷의 revision을 각각 receipt의 `afterRevision`, `beforeRevision`과 대조합니다. 스냅샷이 다르면 `previousMismatch`를 반환합니다. `litzsim redo FILE --expect BEFORE --after AFTER --next SNAPSHOT`은 현재 문서와 편집 후 스냅샷을 역방향으로 대조합니다. 편집 후 스냅샷이 다르면 `nextMismatch`를 반환합니다.
- `layout`은 같은 문서 revision의 기호·단자·직각 배선·접속점·교차 점프·라벨과 겹침 진단을 반환합니다. 자동 배선은 [레일과 교차](../layout.md#레일과-교차-줄이기)를 고려하므로 단자를 연결하면 다른 네트의 경로도 바뀔 수 있습니다. 배선 기하는 네트의 단자 배열 순서와 무관하며, 라벨은 소유 기호 주변에 배치합니다. 좌표와 라벨 치수는 [회로도 기하 규약](../layout.md)을 따릅니다.
- 각 기호의 `parameterUnits`는 현재 소자의 파라미터 이름과 `parts TYPE`과 같은 코어 단위를 짝지은 읽기 전용 정보입니다. 예를 들어 신호 입력 전압원과 전류원의 `gain`은 각각 `V/signal`, `A/signal`입니다. 단위가 정의된 파라미터가 없으면 이 필드를 생략합니다.

회로를 만들거나 크게 고칠 때는 `litzsim layout --help`의 배치 규칙과 거기에 적힌 본보기 예제의 배치를 따릅니다. 편집 뒤 `litzsim layout FILE --json`의 `quality` 또는 파일 편집이나 상주 모드 `apply` 응답의 `layout.quality`에서 교차·꺾임·배선 길이와 라벨 수를 확인합니다. `issues`에서 겹침과 배선 실패 위치를 찾고, `labelCandidates`의 네트 ID를 `inspect`의 `pinNets`와 대조해 라벨로 이을 신호를 찾습니다. `findings`에는 이유 없이 먼 부품(`farApart`), 라벨을 돌아가는 선(`labelDetour`), 조금 어긋나 꺾인 선(`jog`), 높이가 어긋난 전력선(`railStep`)이 단자 이름과 잰 값으로 나옵니다. 예를 들어 `{"code":"farApart","netId":"net16","pins":["Notch.out","Peak.in"],"lengthGrid":7}`이면 `Peak`와 그 뒤의 블록을 `Notch` 쪽으로 당깁니다. 배치를 고친 뒤 `layout`을 다시 실행해 전후 수치를 비교합니다. [품질 항목의 계산 기준](../layout.md#도면-품질-요약)

`inspect`, `layout`, `apply` 끝에 `--only`와 쉼표로 구분한 최상위 필드 이름을 넘길 수 있습니다. 예를 들어 `litzsim layout FILE --json --only quality,issues`는 배치 진단을, `litzsim apply FILE --expect REV --ops ops.json --only receipt`는 편집 영수증을 가져옵니다. 선택 응답에는 `ok`, 문서의 `revision`과 [해석 입력의 `simulationRevision`](runs.md)(편집했다면 편집 후 값), 파일 읽기·저장 응답에 있는 `diskRevision`이 함께 나옵니다. `labelWarnings`처럼 조건부 필드도 선택할 수 있으며, 반환할 값이 없는 필드는 응답에서 생략됩니다. 알 수 없는 필드 이름은 가능한 이름을 담은 오류와 함께 거절하며, 이 경우 `apply`는 파일을 쓰지 않습니다.

`litzsim layout FILE --json --only inheritedClocks`로 입력 샘플링을 따르는 PI·적분기의 갱신 시점을 확인합니다. `state`는 매 해석 스텝(`continuous`), 연속 되먹임 고리 안의 예측·수정(`feedback`), 표본 시점(`sampled`), 시점 충돌(`conflict`)을 구분합니다. 입력 경로가 끊겨 시점을 정할 수 없으면 `{"state":"unresolved","pin":"I.in"}`처럼 연결을 확인할 단자 하나를 표시합니다. 서브회로 바깥에서 끊긴 입력은 블록 단자(예: `X1.r`)로 표시합니다. 항목이 생략되면 갱신 시점을 단정할 수 없습니다. 비활성 블록의 여러 출력에서 신호가 끊기면 각 입력에 `inactiveDriver`와 원인 블록(`driver`), 입력 단자(`pin`)를 표시합니다.

| `state` | 의미와 확인할 곳 |
| --- | --- |
| `inactiveDriver` | `driver`의 상태 때문에 `pin`에 신호가 오지 않습니다. 구동원의 상태를 확인합니다. `bypassed: true`이면 통과 블록의 입력 연결을 확인합니다. |
| `algebraicLoop` | `blocks`의 블록이 지연 없이 서로의 출력을 계산합니다. 고리 안에 샘플러를 넣어 계산 순서를 정할 수 있습니다. |
| `clockedFeedback` | 연속 되먹임 고리(`blocks`)에 샘플링 시점이 지정된 블록 또는 입력(`source`)이 있습니다. 고리 안에 입력 시점에 맞춘 샘플러를 넣거나 고리와 입력의 샘플링 설정을 해제합니다. |
| `definitionOnly` | `--in`으로 본 정의에서 입력 포트의 영향을 받습니다. 전달함수나 자체 샘플링 시점이 있는 PI를 거쳐도 바깥에서 고리가 닫힐 수 있습니다. 샘플러에서는 이 의존 관계가 끊깁니다. `update`는 정의 안에서만 계산한 결과입니다. 예를 들어 `{"state":"definitionOnly","update":{"state":"feedback"}}`이면 바깥 입력에 따라 실행이 거절될 수도 있습니다. |

`litzsim layout FILE --json --only labelGroups`는 같은 시트에서 이름이 같은 네트 라벨이 둘 이상이면 묶음별로 소자 ID 배열을 반환합니다. 예를 들어 `control-signals-labels.litzsim`의 `labelGroups`는 `[["STEP_FROM","STEP_TO"]]`입니다. 해당 묶음이 없으면 이 필드는 생략됩니다.

### 실행 끝 상태를 초기값으로 적용하기

`litzsim apply-end-state FILE RUN_DIR`로 완료한 [일반 과도 실행](runs.md#실행-기록)의 `source`와 바뀔 값 `changes`를 확인합니다. 인덕터에는 p→n 전류(`initialCurrent_A`), 커패시터에는 ESR 안쪽의 p−n 전압(`initialVoltage_V`)을 넣습니다. 파형을 기록하지 않은 소자에도 적용됩니다. 적용 뒤 실행하면 **새 0초**에서 시작합니다. 스위치 도통 상태와 수치 적분 이력은 이어지지 않습니다.

예를 들어 다음과 같이 개루프 벅을 별도 폴더에서 실행합니다. 첫 블록은 회로를 편집하지 않습니다.

```powershell
. {
    $buck = New-LitzSimCopy examples/buck.litzsim initial-work buck.litzsim
    $run = Invoke-LitzSim start $buck.FullName
    do {
        Start-Sleep -Milliseconds 100
        $state = Invoke-LitzSim status $run.runDirectory
    } while ($state.state -in 'running', 'stopping')
    if ($state.state -ne 'completed') { throw $state.state }
    $plan = Invoke-LitzSim apply-end-state $buck.FullName $run.runDirectory
    $plan.source
    $plan.changes | ConvertTo-Json
}
```

확인한 회로의 전체 `revision`과 새 폴더를 지정하면 한 번에 적용합니다. 회로를 덮어쓰기 전에 그 폴더에 직전 파일 `previous.litzsim`과 편집 영수증 `receipt.json`을 보관합니다. 이미 있는 폴더는 쓰지 않습니다.

```powershell
$edit = Invoke-LitzSim apply-end-state $buck.FullName $run.runDirectory --expect $plan.revision --undo-dir initial-work/undo
```

부하나 종료 시각은 적용 뒤에 바꾸세요. 다른 편집을 하기 전에 바로 되돌리려면 다음 명령을 실행합니다.

```powershell
Invoke-LitzSim undo $buck.FullName --expect $edit.receipt.afterRevision --before $edit.receipt.beforeRevision --previous $edit.previous
```

- 현재 형식으로 저장한 회로에서 최상위의 독립적인 L·C와 직류 전원, 저항, 고정 PWM, NMOS, 다이오드, 접지, 라벨, 전압계·전류계·노드 전압계를 지원합니다. 비활성·통과 소자는 제외합니다. 초기값이 수식이거나 제어기·샘플러·디지털 PWM·사인 전원·변압기·활성 서브회로 등이 있으면 전체 적용을 거절합니다.
- 종료 시각이 적용 해석 격자와 모든 고정 PWM의 주기 시작에 맞아야 합니다. 스위치에 병렬인 커패시터처럼 전압이 제약되는 연결이나 독립적으로 정할 수 없는 인덕터 전류, 원 실행과 새 0초 풀이의 저장량 충돌·첫 표본 충돌·임시 구동 영향도 확인합니다.
- 예를 들어 `boost-dcm.litzsim`의 C1 초기 전압을 숫자 68 V로 바꾸고 ESR을 0.07 Ω으로 설정해도 다이오드와 NMOS를 거친 경로가 C1 전압을 제약할 수 있어 `capacitorLoop`로 거절합니다.
- `simulationRevisionConflict`이면 실행 뒤 해석 입력이 달라졌습니다. 배치만 바꾼 경우에는 다시 실행할 필요가 없습니다. 미리보기 뒤 배치를 바꿔 `revisionConflict`가 나면 다시 미리보세요. `endStateUnavailable`이면 `reason`과 `targetId`에서 이유와 대상을 확인하세요. `rerunRequired`이면 끝 상태 파일이 없으므로 `start`로 다시 실행합니다. `run FILE OUT`은 파형 파일만 만듭니다.

### 수식 오류 위치

변수·숫자 파라미터·전달함수·수식 블록의 수식 오류에 위치를 알 수 있으면 `error.expression`이 `{"reason":"unknownFunction","start":0,"end":5}`처럼 옵니다. `start`와 `end`는 `path`가 가리키는 수식 문자열 안의 위치이며 UTF-16 코드 단위로 셉니다. JavaScript 문자열의 인덱스와 같으므로 `text.slice(start, end)`나 입력 칸의 `setSelectionRange(start, end)`에 그대로 넣습니다. `end`는 포함하지 않습니다. 한글은 한 글자가 1, 이모지는 2이고 줄바꿈도 한 글자로 셉니다. 수식이 끝나서 생긴 오류는 `start`와 `end`가 모두 문자열 길이입니다. 기존 `reason`(`syntax`, `undefined`, `domain`, `cycle` 등)과 영문 `message`는 그대로 옵니다. `message`의 `at byte N`은 예전처럼 UTF-8 바이트 위치입니다.

| `expression.reason` | 뜻 | 가리키는 범위 |
| --- | --- | --- |
| `undefinedVariable` | 정의되지 않은 변수 또는 수식 블록의 이름 | 그 이름 |
| `infinityNotAllowed` | `inf`를 쓸 수 없는 자리. [PI·리미터·적분기의 한계](file-format.md#제한-없는-한계)에 단독으로만 씀 | `inf` |
| `infinitySpelling` | `Inf`, `infinity`처럼 쓴 무한대. 한계에는 소문자 `inf`만 씀 | 그 이름 |
| `finiteLimitRequired` | 순환 적분기의 한계가 무한대. 먼저 숫자로 정할 한계를 `message`에 모두 표시 | 한계 전체 |
| `cycle` | 순환 참조 | 순환을 만드는 이름(`chain`도 함께 옴) |
| `unknownFunction` | 모르는 함수 | 함수 이름 |
| `argumentCount` | 함수 인자 수가 맞지 않음 | 함수 이름부터 닫는 괄호까지 |
| `expectedCall` | 함수 이름 뒤에 `(`가 없음 | 함수 이름 |
| `unclosedParenthesis`, `unclosedBracket` | 닫는 `)` 또는 `]` 없이 수식이 끝남 | 닫히지 않은 여는 괄호 |
| `unmatchedParenthesis` | 짝이 없는 닫는 괄호 | 그 괄호 |
| `invalidUnit` | 숫자 뒤의 잘못된 접두어·단위 | 숫자 뒤 글자 |
| `ambiguousUnit` | 단위 글자가 변수 이름과 같음 | 단위 부분 |
| `invalidNumber` | 지수 숫자가 없는 등 잘못된 숫자 | 그 숫자 |
| `sNotAllowed` | `s`나 `tf`를 쓸 수 없는 자리(숫자식, 함수 인자) | `s` 또는 `tf` |
| `sExpressionNotAllowed` | 숫자가 필요한 자리에 s-수식 변수 | 그 변수 이름 |
| `ambiguousName` | 수식 블록의 `t`, `x`, `x1`… 이 회로 변수와 겹침 | 그 이름 |
| `invalidCharacter` | 수식에 쓰지 않는 글자(한글, 따옴표, `#` 등) | 그 글자, 글자가 이어진 단어면 단어 전체 |
| `expectedOperand` | 숫자·이름·여는 괄호가 필요한 자리 | 그 자리의 글자 |
| `expectedOperator` | 연산자나 쉼표가 필요한 자리 | 그 자리의 글자 |
| `expectedCoefficients` | `tf`에 계수 배열 `[...]`이 없음 | 그 자리의 글자 |
| `orderTooHigh` | `tf` 계수 배열의 차수 초과 | 그 배열 |
| `tooDeep` | 괄호·함수 중첩이 너무 깊음 | 그 자리 |

0으로 나누기나 정의역 밖의 함수 값처럼 계산 중에 생기는 오류에는 `expression`이 없습니다. 화면은 `expression.reason`으로 한국어 안내를 고릅니다.

### 회로도를 SVG로 저장하기

`litzsim schematic FILE OUT.svg [--in NAME] [--issues]`로 저장된 회로도 한 장을 내보냅니다. 예를 들어 다음 두 명령은 각각 RC 전체와 PFC 정의 내부를 그립니다. `schematic-work` 폴더가 이미 있으면 그리기 전에 멈춥니다.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $work = (New-Item -ItemType Directory -Path schematic-work).FullName
    Invoke-LitzSim schematic examples/rc.litzsim "$work/rc.svg"
    Invoke-LitzSim schematic examples/pfc-cllc-system.litzsim "$work/stage.svg" --in PFC --issues
}
```

출력 경로는 소문자 `.svg`로 끝나야 합니다. **같은 이름의 파일이 있으면 덮어씁니다.** 같은 폴더에서 임시 파일을 완성한 뒤 원자적으로 교체합니다. 빈 도면이나 없는 정의 이름은 거절합니다. `--in`에는 블록의 소자 ID 대신 정의 이름을 씁니다.

흰 바탕에 기호·배선·라벨·비활성·통과 표시를 그립니다. 격자와 선택 표시, 기록 배지, 편집 손잡이는 넣지 않습니다. `--issues`를 붙이면 겹침과 배선 문제에 점선 상자를 그립니다. 상자를 숨겨도 짝 없는 라벨의 경고색은 유지됩니다.

응답의 `file`은 출력 경로, `width`와 `height`는 픽셀 크기(장면 1단위가 1픽셀), `bytes`는 파일 크기입니다. `revision`은 `--in`을 써도 회로 파일 전체를 기준으로 합니다. `warnings`에는 상자 표시 여부와 관계없이 `layout`의 `labelWarnings`와 `issues`를 순서대로 담습니다.

그림에는 도면에 쓰는 글자만 남긴 Pretendard가 `LitzSim Schematic Sans`라는 이름으로 들어 있습니다. 브라우저처럼 SVG 안의 글꼴을 읽는 프로그램에서는 글꼴이 없는 PC에서도 편집 화면과 같은 글자 모양과 폭으로 보입니다. 이름과 값은 글자 폭 그대로 쓰며 상자에 맞춰 늘이거나 누르지 않습니다. 내장 글꼴 때문에 그림 한 장이 약 17 KB 커집니다.

내장 글꼴을 읽지 않는 프로그램은 Pretendard Variable, Pretendard, Noto Sans KR, 맑은 고딕(Malgun Gothic), Segoe UI, sans-serif 순으로 설치된 글꼴을 찾습니다. 한글처럼 내장 글꼴에 없는 글자도 이 순서로 찾습니다. 이때는 글자 폭이 달라 이름이 상자보다 조금 길거나 짧게 보일 수 있습니다. 글꼴의 라이선스 고지는 배포 묶음의 `vendor/litzsim-schematic-sans/NOTICE.txt`에 있습니다.

### 편집 연산

| `ops.json`의 `op` | 필드 |
| --- | --- |
| `add` | `type`, 선택 `grid: [x,y]`(기본 `[0,0]`). 블록은 `definition`과 시계 입력별 PWM `clockInputs`를 함께 적습니다. `multiply`에는 처음 입력 연산을 `inputs`로 적을 수 있습니다(생략하면 `**`, 나눗셈은 `*/`). 새 ID는 종류별 접두어에 쓰이지 않은 가장 작은 번호를 붙이며, 대소문자만 다른 ID도 쓰인 번호로 봅니다. 직류·사인·신호 입력 전압원 `V`, 신호 입력 전류원 `I`, 저항 `R`, 인덕터 `L`, 커패시터 `C`, 다이오드 `D`, N채널 MOSFET `Q`, 시간 제어 스위치 `SW`, PWM `PWM`, 전압계 `VM`, 전류계 `AM`, 접지 `GND`입니다(예: `R1`, `GND1`). 기존 파일의 ID는 바꾸지 않습니다. |
| `move` | `id`, `grid: [x,y]` |
| `paste` | `fragment`에 아래 [조각 JSON 객체](#회로-조각), 선택 `grid: [x,y]`. `grid`는 복사한 소자 중심 중 최소 x·y를 옮길 위치입니다. 생략하면 모든 소자를 오른쪽과 아래로 두 격자씩 옮깁니다. 겹침은 `move`와 같이 도면 진단에 나타납니다. 정의를 같은 파일에서 다시 쓰거나 조각 밖의 PWM을 따를 때는 선택 `documentId`와 `clocks`를 [회로 조각](#회로-조각)에 설명한 대로 적습니다. |
| `rotate` | `id`. 현재 자세에서 시계 방향으로 90° 회전합니다. |
| `rotateGroup` | `ids` (소자 ID 배열, 하나 이상). 소자의 위치와 자세를 묶음 중심에서 시계 방향으로 90° 돌립니다. |
| `mirror` | `id`, `axis`(`horizontal`은 좌우, `vertical`은 상하). 회로도 축을 기준으로 반전합니다. |
| `mirrorGroup` | `ids` (소자 ID 배열, 하나 이상), `axis` (`horizontal` 좌우, `vertical` 상하). 소자의 위치와 자세를 묶음 중심을 지나는 축을 기준으로 뒤집습니다. |
| `setParameter` | `id`, `key`(예: `resistance_ohm`), `value`(합산·곱셈의 `inputs`·`iconShape`와 라벨의 `text`는 문자열, 숫자 파라미터는 숫자 또는 수식, [PI·Type II·적분기·리미터의 한계](file-format.md#제한-없는-한계)는 `"-inf"`·`"inf"`도 가능, 전달함수의 `expression`은 s 수식, `numerator`·`denominator`는 숫자·수식 배열 또는 공백·쉼표로 구분한 숫자 문자열, `initialState`는 숫자 배열 또는 공백·쉼표로 구분한 숫자 문자열). [전달함수](control.md#전달함수)에서 모드 전환과 초기 상태 규칙을 설명합니다. |
| `setVariable` | `name`, `value`(숫자 또는 수식 문자열) |
| `renameLabelGroup` | 기준 라벨 `id`, 새 이름 `text`. 기준 라벨과 이름이 같은 라벨을 모두 바꿉니다. 이름 비교 시 양끝 공백을 제거하고 유니코드 소문자로 변환합니다. |
| `renameVariable` | 현재 `name`, 새 `newName`. 새 이름은 영문자나 밑줄로 시작하고 영문자·숫자·밑줄만 씁니다. 현재 이름이 없거나 새 이름이 이미 쓰이거나 [예약어](file-format.md#변수와-수식)이면 거절합니다. 새 이름이 단위 또는 수식 블록의 지역 이름과 겹쳐 모호해지는 식은 오류의 `path`에서 확인합니다. |
| `removeVariable` | `name`. 배치 끝에 직접 사용처가 남으면 거부합니다. |
| `setRecording` | `id`, `quantity`(`voltage`, `current`, `output` 중 하나), `enabled`(`true` 또는 `false`). 지원 여부는 `layout`의 소자별 `recordable` 배열에 표시됩니다. |
| `setShowName` | `id`, `show`(`true` 또는 `false`). 접지를 포함한 소자의 도면 이름을 변경합니다. 네트 라벨은 이 연산을 지원하지 않습니다. |
| `setShowValue` | `id`, `show`(`true` 또는 `false`). 소자의 도면 값 라벨을 숨기거나 다시 표시합니다. [값 라벨 표](../layout.md#라벨)에 없는 소자는 이 연산을 지원하지 않습니다. |
| `connect` | `a`, `b`(`Q1.g`처럼 소자 ID와 단자명). 선택 필드 `viaGrid`, `attachA`, `attachB`로 꺾임과 분기 위치를 지정합니다. |
| `moveJunction` | `netId`, `atGrid`, `toGrid`. 단자가 붙지 않은 분기점을 옮깁니다. |
| `dragSegment` | `netId`, `segment`, 정수 `deltaGrid`. 가로선은 y, 세로선은 x에 격자 수를 더합니다. |
| `setNetRoute` | `netId`와 [직각 트리](file-format.md#고정-배선-경로) `route` 또는 분기점 `junctionGrid: [x,y]` 중 하나를 지정합니다. |
| `clearNetRoute` | `netId`의 고정 경로와 경유점을 지우고 자동 배선으로 돌립니다. |
| `disconnect` | `pin` |
| `delete` | `id` |
| `rename` | `id`, `newId`. 소자의 ID를 바꾸고 `nets`의 단자, `layout`, `bends`, `routes`를 함께 고칩니다. 새 ID는 영문자로 시작하는 영문자·숫자·밑줄 32자 이하이고, 회로의 다른 소자 ID와 대소문자를 무시하고 달라야 합니다. 같은 ID, 빈 ID, 규칙 위반은 바꿀 소자 ID를 `targetId`로 담은 오류로 일괄 편집을 취소합니다. PWM을 가리키는 표본 및 계산 시계도 함께 갱신합니다. |
| `setSimulation` | `key`가 `timeStep_s`, `stopTime_s`, `outputStart_s`, `outputStep_s`이면 `value`는 초 단위 숫자(두 간격은 [수식 문자열](file-format.md#변수와-수식)도 허용). `outputStart_s`와 `outputStep_s`는 `null`로 지우며, 각각 0초부터 기록하고 모든 스텝을 저장합니다. |
| `insertInBranch` | `type`(예: `ammeter`, `currentSensor`), `layout` 전기 선분의 `terminals`, `from`, `to`. 선분을 끊고 소자를 직렬로 넣습니다. 중점에 놓았을 때 고정선과 충돌하면 같은 선분 안에서 중점에 가장 가까운 빈자리를 찾습니다. 고정선을 지킬 자리가 없으면 중점에서 문제가 된 네트만 자동 배선으로 돌립니다. 첫 전기 단자(전류계와 전류 센서의 `p`)는 `terminals[0]` 쪽에 연결하므로 `terminals[0]`에서 `terminals[1]` 쪽으로 흐르는 전류가 양수입니다. 3격자 이하에서 전류계나 전류 센서가 이웃 기호와 겹치면 연산을 거절합니다. [가지에 끼우기](../layout.md#가지에-끼우기) |
| `removeBranch` | `layout` 선분의 `terminals`, `from`, `to`. 선택한 선분에서 네트를 나누고, 단자가 하나만 남은 쪽은 미접속으로 만듭니다. [가지 끊기](../layout.md#가지-끊기) |

묶음 중심은 선택한 소자 중심 좌표의 최소·최대 사이 중점입니다. 중점이 격자 사이에 있으면 좌표축마다 ID 정렬상 첫 소자 쪽 격자를 사용합니다. 연결은 유지하며, 겹침은 이동과 같이 도면 진단에 표시합니다.

### 네트 경로 고정과 자동 복귀

[PFC 서브회로 예제](../../examples/pfc-stage.litzsim)의 정의 `PfcControl`에서 `Duty1`은 이미 [34,33]에 분기점이 고정돼 있습니다. 자동 배선에서 시작하려면 먼저 아래의 `clearNetRoute`를 적용합니다. 사본에서 `litzsim inspect pfc-stage.litzsim --json --in PfcControl --only pinNets`로 `Duty1.out`의 파일 네트 ID와 revision을 확인합니다. 아래 배열을 `ops.json`으로 저장하고 `litzsim apply pfc-stage.litzsim --expect REV --ops ops.json --in PfcControl`에서 REV에 그 revision을 넣습니다. revision은 정의가 아니라 파일 전체의 값입니다. 최상위 네트를 고칠 때는 `--in`을 뺍니다.

```json
[{"op":"setNetRoute","netId":"Duty1","junctionGrid":[34,33]}]
```

세 단자에서 지정한 격자점으로 모이는 T를 만들면 `layout.junctions`의 장면 좌표는 [1088,1056]입니다. 트리 전체를 직접 지정하려면 `junctionGrid` 대신 `"route":{"points":[[34,30],[42,30],[26,33],[34,33],[34,36],[42,36]],"edges":[[0,1],[0,3],[2,3],[3,4],[4,5]],"pins":{"Cmp1H_inner.plus":1,"Cmp1L_inner.minus":5,"Duty1.out":2}}`를 넣습니다. 처음 고정할 때 그 네트에 연결된 단자들의 경유점만 지웁니다.

`layout.fixedNetIds`에서 고정된 네트를 확인합니다. `receipt.routeChanges`의 각 항목은 범위 `scope`(최상위는 null), `netId`, 전후 상태 `before`와 `after`(`absent`, `auto`, `bends`, `fixed`), 가지를 다시 찾은 단자 `reroutedPins`를 담습니다. 경로만 바꾸면 `receipt.nets`는 비어 있고 단자 연결과 측정 방향은 유지됩니다.

고정선이 있는 도면에 일반 소자를 추가하거나(`add`) 연결하지 않은 일반 소자를 지울 때는(`delete`) 고정선을 풀지 않습니다. 이미 `routeFailed`가 있으면 빈자리의 소자 하나로도 배선 탐색에 쓰는 행과 열이 바뀌어 그리지 못한 선이 달라질 수 있습니다. 이때 그리지 못한 가지 수가 늘지 않고, 편집 후의 행과 열에서 편집 전 도면을 다시 그려도 똑같은 단자들이 이어지지 않으면 편집을 허용합니다. 전기적 연결은 그대로이고 `layout.issues`에 `routeFailed`가 남습니다. 소자를 추가하거나 지워서 생긴 새 단선이나 고정선 충돌은 여전히 거절합니다.

소자 이동·회전·반전(묶음 포함), 직렬 삽입, 서브회로 접기·펼치기와 포트 편집에서는 고정선을 먼저 지킵니다. 복구할 수 없거나 새 충돌·단선이 생기면 원인이 된 고정 네트만 자동 배선으로 돌리고 다시 검사합니다. 같은 위치에서 고정선을 모두 빼도 이어지지 않는 단자 쌍은 편집을 허용하고 `layout.issues`에 `routeFailed`를 남깁니다. 그 쌍 때문에 고정선을 풀지는 않습니다. 자동 전환 자체는 단자 연결을 바꾸지 않습니다. `undo` 한 번으로 편집과 고정선을 함께 복원합니다.

자동 전환된 항목에만 `yielded: true`가 붙습니다. 벅에서 C1을 [18,6]으로 내리면 `receipt.routeChanges`에 `{"scope":null,"netId":"ground","before":"fixed","after":"auto","reroutedPins":[],"yielded":true}`가 오고 `layout.fixedNetIds`에는 `input`만 남습니다. 삽입이나 접기로 새 ID가 생기면 결과 도면의 범위와 ID로 기록하므로 `before`가 `absent`일 수도 있습니다. 펼칠 때 내부 고정선이 기존 자동 네트에 합쳐지면서 풀리면 결과 네트의 전후 상태는 모두 `auto`입니다. 수동 해제와 자동 전환이 한 배치에 있어도 `yielded`로 구별합니다.

- 소자를 이동·회전·반전하면 끝 선분부터 늘이거나 줄입니다. 그 자리에 이을 수 없으면 남은 고정선에서 새로 붙을 자리를 찾습니다. 늘인 선분이 같은 가지의 다른 구간을 가로지를 때도 이렇게 합니다. 예를 들어 벅 귀환선을 고정하고 C1을 [18,4]에서 [18,3]으로 옮기면 아래 선분만 늘어나고 `reroutedPins`는 비어 있습니다. 원래 자리에서 [17,4]로 옮기면 바로 아래 [17,6]에 새 분기가 생기고 옛 [18,6] 분기는 사라집니다. `reroutedPins`는 `["C1.n"]`입니다.
- 연속된 `move`는 마지막 위치를 함께 적용합니다. 네트 전체를 같은 거리와 방향으로 이동하거나 함께 회전·반전하면 고정선도 따라갑니다. `rename`은 고정선의 단자 이름을 갱신합니다. 포트라면 사용처 블록의 단자 이름도 함께 바뀝니다.
- `disconnect`와 `delete`는 더 이상 단자로 이어지지 않는 가지를 잘라냅니다. 고정선에 `connect`로 다른 네트를 이으면 양쪽 모양을 가져와 한 번 잇고 고정합니다. 두 네트 중 `a`의 ID가 남습니다. 두 네트가 점프로 교차해 연결할 수 없으면 오류 메시지에서 두 네트 ID와 교차 위치(장면 좌표)를 확인할 수 있습니다. 둘 다 고정돼 있고 자동 배선을 허용한다면 한 배치에서 양쪽 ID에 각각 `clearNetRoute`를 적용한 뒤 연결합니다.
- `insertInBranch`로 전류계를 넣으면 `from` 쪽은 원래 네트와 p, `to` 쪽은 새 네트와 n을 받습니다. 연속된 `removeBranch`에는 첫 절단 직전의 도면을 씁니다. 끊은 양쪽에 같은 이름의 라벨을 연결하면 해석상 연결되지만 파일 네트와 고정선은 각각 유지됩니다.

직접 경로 편집이 거절되면 `operationFailed`의 `reason`, `targetId`, `message`와 함께 위치를 알 수 있는 경우 `sceneArea`가 옵니다. `min`과 `max`는 장면 좌표 [x,y]입니다. 두 값이 같으면 한 점입니다. 고정선과 겹치면 충돌 영역을, 경로를 찾지 못하면 해당 단자나 요청한 이동 구간 등 진단 대상을 표시합니다.

아래 배열로 바꾸고 새 revision으로 적용하면 자동으로 돌아갑니다. 고정 전 경유점까지 복원하려면 고정 작업을 `undo`합니다.

```json
[{"op":"clearNetRoute","netId":"Duty1"}]
```

직접 경로를 고치는 `setNetRoute`·`moveJunction`·`dragSegment`·위치 지정 `connect`와 수동 해제 `clearNetRoute`에는 자동 전환을 적용하지 않습니다. 대상이나 좌표가 잘못되면 배치 전체가 취소됩니다. 이런 직접 편집에 고정선이 관여하면 도면의 실제 선을 확인합니다. 편집 뒤에도 같은 네트에 남는 단자끼리 기존 연결이 끊기거나 고정선 충돌이 새로 생기면 배치 전체를 취소합니다. 단자가 둘 이상인 네트에서 어떤 단자가 다른 단자와 하나도 이어지지 않으면 편집 전에도 그 단자가 같은 상태였을 때만 허용합니다. 혼자 쓰던 네트의 단자를 다른 네트에 연결할 때도 적어도 한 단자와 선이 이어져야 합니다. 연결이 그대로라면 자동 배선 실패의 표시나 네트 ID만 바뀌어도 편집할 수 있습니다. `operationFailed`의 `operation`, `targetId`, `reason`, `path`와 메시지를 확인합니다. 분기점이나 선분을 옮길 때 `unknownNet`이 나오면 메시지의 요청 좌표를 확인하고 `hint`에 따라 같은 범위의 `layout`을 다시 조회해 네트와 대상을 고릅니다. 충돌한 선을 자동 배선으로 바꿔도 된다면 해당 범위에서 `clearNetRoute`를 적용한 뒤 다시 시도합니다.

### 분기점과 선분 옮기기

`layout.junctions[].at`은 장면 좌표입니다. 한 칸이 32이므로 [1088,1056]은 격자 [34,33]입니다. 원본 PFC 서브회로 예제의 사본에서 위와 같이 `--in PfcControl`을 붙여 다음 배열로 T점을 오른쪽 한 칸 옮깁니다. 이웃 단자나 다음 분기점까지의 가지만 다시 찾습니다. 단자가 붙은 분기점은 옮길 수 없고 두 분기점을 합칠 수도 없습니다.

```json
[{"op":"moveJunction","netId":"Duty1","atGrid":[34,33],"toGrid":[35,33]}]
```

별도의 원본 사본에서 T점 위쪽 세로선만 오른쪽 한 칸 밀려면 다음과 같이 합니다. `segment`에는 연산 직전 `layout.segments`의 해당 항목을 그대로 복사합니다. `from`과 `to`는 장면 좌표 그대로 쓰고 `terminals` 순서도 유지합니다. 안쪽 `netId`는 생략할 수 있습니다.

```json
[{"op":"dragSegment","netId":"Duty1","deltaGrid":1,
  "segment":{"terminals":["Cmp1H_inner.plus","Cmp1L_inner.minus"],"from":[1088,960],"to":[1088,1056]}}]
```

인접한 선은 늘이거나 줄이고 단자는 원래 자리에 둡니다. 분기점에서 새 끝점까지 같은 네트의 선분이 이미 있으면 그 선을 따라 분기점이 움직입니다. 예를 들어 위 연산에서 `deltaGrid`를 `-1`로 바꾸면 분기점이 [34,33]에서 [33,33]으로 옮겨지고 아래쪽 세로선은 원래 자리에 남습니다. 기존 선이 없는 쪽으로 밀면 원래 분기점에서 새 끝점까지 직각으로 잇습니다. 선이 겹치거나 이웃 가지가 뒤집히는 방향은 거절합니다. 편집 뒤에는 `layout`에서 선분을 다시 고릅니다.

### 꺾임과 분기 위치를 지정해 연결하기

[벅 예제](../../examples/buck.litzsim)에서 게이트 선을 끊고 두 격자점에서 차례로 꺾어 다시 잇는 배치입니다. 각 점에서 실제로 방향이 바뀌어야 합니다.

```json
[{"op":"disconnect","pin":"Q1.g"},
 {"op":"connect","a":"PWM.out","b":"Q1.g","viaGrid":[[7,4],[7,3]]}]
```

기존 도선 위의 정확한 위치에서 분기하려면 `a` 쪽에 `attachA`, `b` 쪽에 `attachB`를 줍니다. 각각 `segment`와 그 선분 위의 격자점 `grid`를 받습니다. 다음은 y=0과 y=6에 있는 두 수평선을 잇는 예입니다. 각 선택자는 해당 단자의 파일 네트에 속해야 합니다. 점프 위에 붙이거나 이미 같은 네트에 경로를 추가할 수 없습니다.

```json
[{"op":"connect","a":"l.ref","b":"m.ref",
  "attachA":{"segment":{"terminals":["l.ref","r.ref"],"from":[-160,0],"to":[160,0]},"grid":[-2,0]},
  "attachB":{"segment":{"terminals":["m.ref","t.ref"],"from":[-160,192],"to":[160,192]},"grid":[2,6]},
  "viaGrid":[[-2,3],[2,3]]}]
```

위 직접 편집은 자동 네트의 현재 모양을 가져와 결과를 고정합니다. 빠진 가지가 있으면 먼저 장애물을 옮기거나 `setNetRoute`로 완전한 경로를 지정합니다. 위치를 지정하지 않은 `connect`는 두 쪽 모두 자동이면 자동 배선을 유지합니다.

### 소자 비활성과 통과

`apply`의 `setState`에 소자 ID와 상태를 넣습니다. 아래 배치는 PFC–CLLC 시스템 예제의 사본에서 CLLC를 빼고 11 kW 정격 대체 저항을 켭니다. `inspect`로 얻은 현재 revision을 `--expect`에 넣고 배치를 `--ops`로 전달합니다.

```json
[
  {"op":"setState","id":"X2","state":"disabled"},
  {"op":"setState","id":"Rload","state":null}
]
```

원본 사본에서 PFC 대신 DC 링크 전원을 쓰려면 `X1`을 비활성으로 바꾸고 `Vlink`의 상태를 `null`로 설정합니다. 원래 조합으로 돌리려면 블록은 `null`, 대체 소자는 `"disabled"`로 설정합니다. 기본 실행은 기동 구간 2 ms를 기록합니다.

LPF를 통과시키려면 해당 전달함수에 `{"op":"setState","id":"TF1","state":"bypassed"}`를 적용합니다. `parts TYPE`의 `bypass`는 `short`(전기 단락), `signalThrough`(입력에서 출력으로 직접 연결), `null`(통과 미지원) 중 하나입니다. 종류별 동작과 채널 보존 규칙은 [소자 상태 규격](file-format.md#소자-상태)을 참고합니다.

`inspect`의 `document.parts`에서 현재 상태를 확인합니다. 상태 필드가 없으면 정상입니다. `inspect --only flat`은 상태를 반영한 실행 회로를 보여 줍니다. `apply --in NAME`이나 상주 모드 `apply`의 `in`으로 공유 정의 안 소자의 상태를 바꿉니다.

한 번의 `apply`에서 서브회로를 가져와 펼친 뒤 배선을 편집할 때, 통과를 지원하지 않는 소자가 `bypassed`이면 도면을 계산하는 연산에서 편집이 중단됩니다. 오류의 `reason`은 `unsupportedBypass`이고 `targetId`와 `path`는 펼친 소자와 상태 필드를 가리킵니다. 예를 들어 `X1_Y`와 `/parts/X1_Y/state`가 표시되면 가져올 정의에서 해당 소자의 `state`를 지우거나 `disabled`로 바꾸세요.

다음 실행 거절 진단의 `error.code`는 `invalidCircuit`입니다. `reason`으로 원인을 구분하고, `targetId`에서 찾아갈 소자 또는 단자 ID를 읽습니다. 서브회로 안의 ID는 `X1/LPF` 같은 경로입니다. 관련 ID가 있으면 `relatedIds`에 담고 영문 상세는 `message`에 둡니다.

| `reason` | `targetId` | `relatedIds` |
| --- | --- | --- |
| `disabledSignalDriver` | 비활성 신호 구동원 | 구동원을 잃은 단자 ID |
| `bypassedSignalDriver` | 통과 신호 블록 | 구동원을 잃은 단자 ID |
| `unconnectedSignalInput` | 입력을 받는 소자 ID 또는 서브회로 입력 단자 ID | 신호 출력을 다시 연결할 입력 단자 ID |
| `unconnectedTerminal` | ID 순서로 첫 미접속 전기 단자 | `targetId`를 포함한 미접속 단자 ID 전체. 서브회로 블록의 단자는 블록 하나씩 먼저 검사 |
| `missingReferenceGround` | 항상 `ground` | 생략 |
| `disabledSampleClock` | 비활성 PWM 시계 | 그 시계를 쓰는 소자 ID |
| `bypassShortCircuit` | 통과 단락 경로의 첫 소자 | 경로의 나머지 통과 소자 ID, 마지막에 단락된 커패시터 또는 이상 전압원 ID |
| `floatingReference` | 기준 접지가 없는 접지 기준 전압계 | 분리된 섬의 네트 ID |
| `disabledReferenceGround` | 기준 접지를 모두 비활성화했을 때 ID 순서의 첫 접지 | 접지가 여러 개면 `targetId`를 포함한 비활성 접지 ID 전체, 한 개면 생략 |

다음 거절도 `error.reason`으로 구분합니다. 별도 표시가 없으면 `code`는 `invalidCircuit`입니다.

| `reason` | 원인과 관련 정보 |
| --- | --- |
| `multipleSignalOutputs` | 한 네트에서 충돌한 두 출력 단자가 `relatedIds`에 옵니다. |
| `mixedTerminalDomains` | 전기 단자와 신호 단자를 섞었습니다. `relatedIds`는 발견 순서의 두 단자입니다. |
| `injectionRequiresSignal` | AC 주입에 전기선을 연결했습니다. `code`는 `invalidInjection`이며 `relatedIds`는 충돌한 두 단자입니다. |
| `invalidGateDriver` | 게이트가 직접 받을 수 없는 출력입니다. `relatedIds`는 [게이트 단자, 출력 단자]입니다. |
| `invalidGateInverterInput`, `invalidGateLogicInput` | 게이트를 구동하는 NOT 열 또는 논리 회로에 허용되지 않는 신호입니다. `relatedIds`는 [게이트 단자, 거절된 출력 단자], `chain`은 해당 출력에서 게이트까지 거친 블록 ID 순서입니다. |
| `idealVoltageLoop` | 이상 전압 제약이 폐회로를 이룹니다. `code`는 `singularCircuit`이며 `relatedIds`는 루프에 속한 소자입니다. |
| `forwardRootResidual` | 다이오드가 켜지는 시각을 다시 찾아도 순방향 전압 초과가 허용폭 안에 들지 않아 해당 구간을 확정하기 전에 해석을 멈췄습니다. `code`는 `simulationFailed`, `targetId`는 접합 소자이며 `message`에 시각과 초과량, 허용폭이 나옵니다. |
| `invalidSimulationTime` | `targetId`가 가리키는 해석 간격 또는 종료 시각은 양수여야 합니다. |
| `invalidOutputStep` | 저장 간격은 `expected.multipleOf`(해석 간격)의 정수배여야 합니다. 배수는 `minMultiple`부터 `maxMultiple`까지입니다. |
| `invalidOutputStart` | 기록 시작은 0 이상, 종료 시각 미만이어야 합니다. |
| `periodicEventLimitExceeded` | 주기 사건이 10억 회를 넘습니다. `path`가 주파수 칸을 가리킵니다. `actual`에는 `frequency_Hz`, `stopTime_s`, 예상 횟수 `events`(표현 범위를 넘으면 `null`), AC 스윕 여부 `acSweep`이 들어갑니다. `expected`는 허용하는 최대 횟수입니다. |
| `clockPositionOutOfRange` | PWM 시계 위치가 0~1을 벗어났습니다. `path`가 위치 필드를 가리킵니다. |
| `invalidResistance` | 가변 저항의 입력은 양의 유한한 저항값(Ω)이어야 합니다. `relatedIds`에 입력 단자가 옵니다. |
| `unsupportedBuck` | 단일 벅의 연결·방향과 다르거나 지원하지 않는 소자가 있습니다. 아래 벅 관련 사유의 `targetId`는 확인할 소자입니다. |
| `buckInputResistance` | 직류 전원의 `internalResistance_ohm`이 0이 아닙니다. 입력 전류를 평균으로 바꾸면 스위치 도통 중의 전압 강하를 재현할 수 없습니다. |
| `multipleBuckSwitches`, `digitalBuckPwm` | 스위치가 여럿이거나 디지털 PWM을 씁니다. 동기 벅과 데드타임 지정도 제외합니다. |
| `buckLoss` | NMOS 또는 다이오드에 도통 저항이나 순방향 강하를 지정했습니다. |
| `unsupportedBuckControl`, `buckCurrentSample` | 구동 경로·속도·표본 시계가 지원 범위를 벗어나거나 전류를 켜짐 중앙에서 읽지 않습니다. |
| `buckResolution` | 원본 해석 간격은 PWM 주기의 1/5 이하여야 하고 적어도 한 주기는 실행해야 합니다. |
| `buckDiscontinuous` | 인덕터 전류가 흐르지 않거나 도중에 끊기거나 역전합니다. 중단 시 `actual`에서 시각과 전류를 확인합니다. |
| `buckEndVoltage`, `buckComparison` | 종료 평균 전압 오차가 허용폭을 넘거나 전체 파형에서 유효한 대조 수치를 얻지 못했습니다. |

위 표의 수치 오류는 받은 값이 `actual`, 허용 조건이 `expected`입니다. 시간 단위는 초입니다. `minimum`·`maximum`은 경계를 포함하고 `exclusiveMinimum`·`exclusiveMaximum`은 경계를 제외합니다.

### 서브회로 조회와 편집

[서브회로 파일 규격](file-format.md#서브회로)을 참고합니다. `inspect`의 `subcircuits`는 정의마다 단자(`ports`: 이름, 종류, 변), 변수(원본과 기본값), 그 정의를 쓰는 블록의 경로 ID(`usedBy`), 메인에 배치되지 않은 다른 정의 안까지 포함한 블록 유무(`hasBlocks`), 출처, [시계 입력](file-format.md#서브회로-경계를-넘는-샘플링)(`clockInputs`: PWM 종류 `type`과 그 입력을 쓰는 소자 `consumers`)을 반환합니다. `instances`는 블록마다 경로 ID(`X1`, `X1/S1`), 정의 이름, 숫자 값 `variables`와 s-수식 계수 `transferVariables`, 시계 입력마다 실제로 따르는 PWM의 경로 ID `clockInputs`를 반환합니다. 해석기가 실행하는 펼친 회로는 `--only flat`으로만 받으며 `parts`와 `nets`를 담습니다. 회로를 펼칠 수 있으면 `measurements`에 블록 안의 기록 채널도 `X1/L1_A` 같은 이름으로 표시합니다. 각 항목의 `partPath`는 기록 소자 경로입니다. 예를 들어 `measurements["X1/L1_A"].partPath`는 `X1/L1`입니다.

`inspect --json --only recordedMeasurements`는 서브회로를 펼친 뒤 기록할 채널마다 소자 경로(`partPath`), 양(`quantity`), 단위와 측정 단자를 반환합니다. 예를 들어 `X1/L1_A`의 경로는 `X1/L1`이고 양은 `current`입니다. 이 필드는 요청할 때만 나오며 서브회로를 펼칠 수 없으면 조회가 실패합니다.

`inspect --json --only configuredRecordings`는 기록이 켜진 소자와 기록이 고정된 계측기를 경로별로 반환합니다. 값은 상태로 인한 제외가 없으면 `null`, 소자나 상위 블록이 비활성이면 `"disabled"`, 소자가 통과 상태면 `"bypassed"`입니다. 배선이 끝나기 전에도 조회할 수 있습니다. 이 필드는 명시적으로 요청할 때 응답에 추가됩니다.

`inspect`, `layout`, `apply`에 `--in NAME`을 붙이면 정의 `NAME` 안을 하나의 회로처럼 다룹니다. 예를 들어 `litzsim inspect system.litzsim --json --in Stage --only signalFlow`는 정의 안의 신호 흐름을, `litzsim apply system.litzsim --expect REV --ops ops.json --in Stage`는 정의 안의 소자·배선·변수에 기존 연산을 적용합니다. `revision`과 `simulationRevision`은 파일 전체를 기준으로 계산합니다. `--expect`에는 `revision`을 씁니다. 해석 설정과 가져오기는 파일 수준에서 이루어집니다. 블록의 `resolvedParameters`에는 블록이 덮어쓴 값과 정의 기본값을 합친 정의의 숫자 변수 계산값이 들어갑니다. 단자 소자의 이름을 바꾸면 그 정의를 쓰는 모든 블록의 단자 연결이 함께 바뀝니다. 블록에 연결된 단자를 지우면 `reason: "inUse"`와 그 블록 위치(`uses`)를 담은 오류로 거절합니다.

블록은 `{"op":"add","type":"subcircuit","definition":"Stage","grid":[x,y]}`로 추가하며 ID 접두어는 `X`입니다. `--in Stage`에서 `renameVariable`로 정의 변수의 이름을 바꾸면 최상위와 다른 정의에서 `Stage`를 쓰는 모든 블록의 해당 `parameters` 키도 바뀝니다. 값에 적힌 식은 블록이 놓인 회로의 변수를 쓰므로 그대로 둡니다. 숫자 변수의 블록 값은 `setParameter`의 `key`에 정의 변수 이름을 넣어 바꾸고, `value: null`이면 정의 기본값으로 돌아갑니다. 정의에 없는 변수 이름은 거절합니다.

`[{"op":"createSubcircuit","ids":["ZOH_V","REF","ERR","PI_V","DPWM1"],"name":"Regulator"}]`를 `apply`에 넘기면 [디지털 PWM 벅](../../examples/digital-pwm-buck.litzsim)의 제어부를 블록 하나로 접습니다. 경계를 지나는 넷마다 바깥 넷 이름으로 단자를 만들며, 신호 단자 방향은 구동 소자를 기준으로 정합니다. 라벨로 이어진 파일 네트들도 단자는 하나입니다. 라벨이 경계 반대편에 남아 안쪽이나 바깥쪽 파일 네트가 서로 떨어지면 단자가 붙는 파일 네트로 합쳐 선으로 잇습니다. 예를 들어 `pfc` 예제에서 `Error1`, `Error2`, `PI1`, `PI2`를 접으면 라벨 `iref`로 이어졌던 두 기준 입력이 안쪽 `reference_2`에 모입니다. 그쪽에 남은 라벨로 계속 이어지는 파일 네트는 합치지 않습니다. 전기 단자는 그 넷의 바깥 단자가 많이 놓인 방향의 변(왼쪽·오른쪽·위·아래)에 둡니다. 바깥 단자가 양쪽에 같은 수로 있어 선택을 지나가는 넷은 지나가는 방향의 옆 변 가운데 선택 단자에 가까운 변에 둡니다. 포트는 선택한 소자들 바깥에 두고, 연결할 단자까지 다른 선택 소자를 지나지 않고 곧게 닿는 자리를 고릅니다. 같은 변의 포트는 두 칸 이상 띄웁니다. 블록은 선택이 있던 자리에 두고, 그 자리가 다른 소자나 남는 고정선과 겹치거나 도면 진단이 새로 생기면 가까운 빈자리로 옮깁니다. 소자가 빽빽해 가까이에 빈자리가 없으면 도면 바깥쪽 빈자리에 둡니다. 이름이 겹치는 안쪽 소자에는 `_inner` 계열 접미사를 붙입니다. 선택이 쓰던 숫자 변수는 현재 계산값을 정의 기본값으로 저장하고 블록에서 바깥 변수와 연결합니다. 선택이 쓰던 s-수식 변수는 원래 글 그대로 정의 안으로 옮기고, 그 식이 쓰는 s-수식 변수도 함께 옮깁니다. 식이 쓰는 숫자 변수는 위와 같이 블록에서 바깥 변수와 연결하므로 바깥에서 `Kp`를 바꾸면 안쪽 전달함수도 바뀝니다. 바깥 변수는 더 쓰이지 않아도 지우지 않습니다. 블록을 펼치면 안쪽 전달함수는 그 블록 값으로 계산한 계수로 들어갑니다. 샘플 시계와 참조하는 PWM은 같은 쪽에 둡니다.

고정선이 있는 선택을 접으면 안쪽 선은 원래 좌표로 정의에 들어가고, 경계를 넘는 선은 각 도면에 남는 가지와 새 단자를 잇습니다. 같은 라벨 그룹에서 경계를 넘는 고정 파일 네트가 여럿이면 ID 오름차순으로 첫 번째를 씁니다. 포트 이름은 그대로입니다. 고정선을 풀지 않고 이을 수 있는 블록 자리가 후보 가운데 있으면 그 자리를 씁니다. 없으면 새 포트를 더 바깥쪽 자리부터 시도하고, 필요하면 같은 면의 이웃 포트 순서를 바꿔 봅니다. 이 후보들로도 고정을 지킬 수 없으면 안팎에서 각각 자동 전환을 시도합니다. 자동 배선 실패는 도면 진단으로 남깁니다. 떨어진 파일 네트를 합칠 때는 자동 배선 네트를 고정된 쪽에 붙이고 그 네트의 경유점은 지웁니다. 떨어진 네트가 모두 고정돼 합칠 수 없거나 합친 네트를 도면에 이을 자리가 없으면 접기를 취소합니다. 예를 들어 위 선택에서 `voltage_sense_2`를 고정해 두면 `X1.voltage_sense`는 `voltage_sense_2`에 연결됩니다. 경계를 넘는 고정선을 바깥 단자 한 곳에서 나눌 수 있으면 정의 안의 포트 단자를 그 좌표에 놓아 봅니다. 블록 단자의 위치나 순서가 바뀌거나 정의 안에 도면 진단이 생기면 기존 포트 배치를 유지합니다.

펼칠 때는 포트에 남겨 둔 선을 원래 바깥 단자에서 이어 직선과 꺾임을 복원합니다. 블록이 선택의 중심에서 벗어나 있으면 접을 때의 배치와 바깥 배선이 재현되고 원래 자리가 비어 있을 때만 소자를 그 자리로 되돌립니다. 복원한 도면에 진단이 있거나 원래 경로가 막혀 있으면 현재 블록 위치에서 펼쳐 포트를 뺀 뒤 남은 가지를 다시 잇습니다. 블록을 회전·반전하면 소자와 고정선도 함께 회전·반전합니다.

서브회로 만들기의 다음 거절은 `error.code`가 `operationFailed`이며, 영문 상세는 `message`에 담깁니다. 회로 자체의 검사 오류는 해당 검사의 진단을 반환합니다.

| `reason` | 원인 | `targetId` | `relatedIds` |
| --- | --- | --- | --- |
| `invalidSubcircuitName` | 이름 형식이 맞지 않거나 같은 정의 이름이 이미 있음 | 입력한 정의 이름 | 생략 |
| `enclosingSubcircuitPort` | 현재 정의의 포트를 함께 선택함 | 포트 소자 ID | 생략 |
| `subcircuitLabelSplit` | 라벨 그룹에서 떨어진 파일 네트가 둘 이상 고정돼 있거나, 합친 네트를 이을 선 자리가 없음. 메시지에 나온 같은 그룹의 라벨이나 소자를 함께 선택하세요. | 끊어질 파일 네트 ID | 포트에서 떨어질 단자 |

샘플러나 PI와 그 소자가 따르는 PWM 중 한쪽만 선택해도 만들 수 있습니다. PWM이 밖에 남으면 정의 안의 소자는 `@sync`를 쓰고 새 블록의 `clockInputs`가 그 PWM을 가리킵니다. PWM이 여럿이면 `sync2`부터 번호를 붙입니다. PWM이 안으로 들어가면 밖에 남은 소자의 참조가 `X1/PWM`으로 바뀝니다. 펼치기, 이름 변경, 복사, 링크 끊기도 이 관계를 유지합니다.

#### 시계 입력 편집

값의 형식은 [서브회로 경계를 넘는 샘플링](file-format.md#서브회로-경계를-넘는-샘플링)을 따릅니다.

| 연산 | 요청 | 동작 |
| --- | --- | --- |
| 블록의 PWM 바꾸기 | `{"op":"setClockInput","id":"X1","input":"sync","pwm":"X2/DPWM1"}` | 블록 하나가 따를 PWM을 바꿉니다. `pwm: null`은 정의가 더는 쓰지 않는 입력을 지웁니다. |
| 새 입력을 모든 블록에 지정 | `{"op":"assignClockInput","input":"fast","blocks":{"/parts/X1":"PWM1","/subcircuits/Outer/parts/X3":"@sync"}}` | 정의 안에서 새 `@fast`를 쓰기 시작할 때 같은 `--in` 배치에 넣습니다. 블록 위치는 `missingClockInput` 오류의 `uses`에 나옵니다. |
| 입력 이름 바꾸기 | `{"op":"renameClockInput","name":"sync","newName":"adc"}` | `--in NAME`으로 실행합니다. 정의 안의 참조와 모든 블록의 키가 함께 바뀝니다. |

정의 안에서 입력을 쓰던 마지막 소자가 없어지면 블록의 해당 `clockInputs` 키도 지웁니다. 거절된 편집은 파일을 바꾸지 않으며 다음 `reason`을 반환합니다.

| `reason` | 원인 | `targetId` | `relatedIds` |
| --- | --- | --- | --- |
| `missingClockInput` | 블록에 정의가 요구하는 시계 입력의 PWM이 없음. 같은 입력이 빠진 블록을 `uses`에 모두 담음 | 첫 블록 ID | 정의 안에서 그 입력을 쓰는 소자 ID |
| `unknownClockInput` | 정의에 없는 입력 이름 | 블록 ID 또는 입력 이름 | 입력 이름 |
| `clockTargetMissing` | 가리킨 PWM이 없음 | 참조한 소자나 블록 ID | 적힌 값 |
| `clockTargetKind` | 가리킨 소자가 요구한 종류의 PWM이 아님 | 참조한 소자나 블록 ID | 적힌 값 |
| `clockInputKind` | 한 입력을 디지털 PWM과 일반 PWM을 따르는 소자가 함께 씀 | 뒤 소자 ID | 앞 소자 ID |
| `clockInputName` | 입력 이름의 형식이 맞지 않거나 이미 쓰임 | 소자 ID 또는 현재 입력 이름 | 적힌 값 또는 생략 |
| `clockInputOutsideDefinition` | 정의 밖에서 `@이름`을 쓰거나 입력 이름을 바꾸려 함 | 소자 ID 또는 입력 이름 | 적힌 값 또는 생략 |
| `clockInUse` | 다른 소자가 따르는 PWM이나 그 PWM이 든 블록을 지움. 위치는 `uses`에 담음 | 지우려던 소자 ID | 따르는 소자나 블록 ID |
| `clockPasteTarget` | 붙여넣을 도면에서 따를 PWM을 정할 수 없음 | 붙이려던 소자 ID | 원래 PWM |
| `clockInputUnresolved` | 정의만 열어 실제 PWM을 정할 수 없는 조회 | 소자 ID | 적힌 값 |

PWM을 다시 고르면 되는 오류에는 그 도면에서 쓸 수 있는 값이 `validClockTargets`에 담깁니다.

아래 연산도 같은 `apply` 배치에 넣습니다. 파일 편집은 배치 전 사본과 양쪽 리비전을 사용해 `undo` 한 번으로 되돌립니다.

| 연산 | 요청 | 동작 |
| --- | --- | --- |
| 링크 끊기 | `{"op":"detachSubcircuit","id":"X2","name":"StageCopy"}` | 정의를 사용하지 않는 새 이름으로 복사해 이 블록만 가리키게 합니다. 가져온 출처는 원래 정의에 남고 하위 정의는 계속 공유합니다. 정의 안의 블록은 `--in NAME`으로 지정합니다. |
| 펼치기 | `{"op":"expandSubcircuit","id":"X1"}` | 최상위 블록 한 단계의 소자와 배선을 꺼냅니다. 포트가 잇던 넷을 합칩니다. 소자 ID는 `X1_L1`처럼 바꾸고 충돌하면 `_2`부터 번호를 붙입니다. 라벨에는 `X1/`를 붙이고 바깥 라벨과 이름이 겹치면 번호로 구분합니다. 안쪽 변수 값은 숫자로 고정하고 소자의 상태와 기록 설정을 보존합니다. 중첩 블록은 연결된 정의를 유지합니다. 블록과 포트의 상태는 먼저 정상으로 돌립니다. |
| 정의 삭제 | `{"op":"removeSubcircuit","name":"Stage"}` | 파일의 최상위나 다른 정의 안에 사용처가 있을 때는 `reason: "inUse"`와 `uses` 목록을 반환합니다. 사용처가 모두 사라지면 삭제합니다. |

정의 삭제와 펼치기는 파일 수준에서 실행합니다. 펼친 뒤에는 소자와 파형 채널 이름이 바뀝니다. v19 파일의 기록 시작 시각(`outputStart_s`)은 링크 끊기와 펼치기 뒤에도 유지됩니다.

고정선이 없는 회로에서 한 배치로 정의를 가져와 바로 펼칠 때, 정의 안의 배선이 존재하지 않는 소자를 가리키면 펼치기 연산에서 `operationFailed`가 반환됩니다. `operation`은 실패한 연산의 순서, `path`는 해당 정의의 경로, `targetId`는 잘못된 단자입니다. 배치 전체가 취소되므로 참조를 고쳐 다시 요청하세요.

가져온 정의를 펼쳤을 때 중첩 블록에 정의 이름이 없으면, 같은 배치에서 그 블록의 값을 바꾸거나 배선 편집을 위해 도면을 다시 그리는 연산이 `operationFailed`로 거절됩니다. 그 블록에 선이 연결돼 있으면 다른 단자를 잇는 `connect`도 기존 연결을 읽을 때 같은 오류를 반환합니다. `targetId`는 정의 이름이 빠진 블록을, `path`는 그 블록의 `definition` 필드를 가리킵니다.

다음은 충전 시스템 예제에서 블록, 정의, 안쪽 블록을 각각 새 파일로 저장하는 명령입니다.

```powershell
& {
    Invoke-LitzSim export examples/pfc-cllc-system.litzsim stage.litzsim --name PFC --block X1
    Invoke-LitzSim export examples/pfc-cllc-system.litzsim defaults.litzsim --name PFC
    Invoke-LitzSim export examples/pfc-cllc-system.litzsim control.litzsim --name PfcControl --block X1 --in PFC
}
```

`export`는 메인에 블록 하나를 놓고 필요한 하위 정의와 실행 설정을 복사합니다. `--block`은 그 블록의 지정값과 수식에 필요한 변수를 포함하고, 생략하면 정의 기본값을 씁니다. 안쪽 블록과 실행 설정이 서로 다른 동명 변수를 쓰면 사본에서 설정 쪽 변수 이름을 구분합니다. 정의의 출처 경로는 복사하지 않습니다. 기존 파일은 덮어쓰지 않습니다.

바깥 PWM이 필요해 블록 하나로 열 수 없을 때만 메인을 비우고 정의와 하위 정의를 저장합니다. 응답의 `definitionOnly`가 `true`이고 `reason`은 `externalPwmRequired`입니다. 블록에 지정한 값이 빠졌을 때만 `omittedParameters`가 `true`입니다. 가져와 배치하면 정의 기본값을 쓰고 대상 회로에서 PWM을 정합니다.

가져오기와 갱신은 따로 실행합니다. 매번 `inspect`로 현재 리비전을 읽어 `REV`를 바꾸세요.

- 처음 가져올 때는 `litzsim import system.litzsim --expect REV --from pfc-stage.litzsim --name PFC`를 실행합니다.
- 기존 출처에서 정의를 다시 읽어 교체할 때만 `litzsim import system.litzsim --expect REV --name PFC --replace`를 실행합니다.

가져오기는 이름을 지정한 정의와 그 안에서 쓰는 정의를 복사합니다. 이름과 내용이 같으면 공유합니다. 내용이 다르면 `--replace`가 필요합니다. 다시 가져와도 블록에서 설정한 값은 보존됩니다. 연결된 단자나 블록 값이 참조하는 변수, 이 파일에서 따르는 PWM이나 지정한 시계 입력이 사라지면 갱신을 거절합니다. 정의 안 PWM의 이름만 바뀌어도 거절합니다. 링크를 끊거나 정의를 가져올 때는 정의 안의 고정선도 함께 복사합니다. 정의를 교체하거나 포트를 편집해 블록 단자 위치가 달라지면 모든 사용처의 고정선을 소자 이동 때처럼 조정합니다. 정의나 사용처에 고정선이 있으면 정의 안과 모든 사용처에서 새 고정선 충돌과 자동 배선 실패를 검사합니다. 포트 편집은 사용처별로 자동 전환을 시도하고, 고정선을 빼도 생기는 단선은 해당 도면의 진단으로 남깁니다. 정의 가져오기는 자동 전환 없이 한 곳이라도 새 문제가 생기면 취소합니다. 오류의 `path`는 문제가 생긴 도면을 가리킵니다. 출처 파일을 옮겼으면 `--replace`와 `--from`으로 새 경로를 기록합니다. 가져온 정의는 `add`로 배치합니다. 기존 정의 변수의 블록 값을 지운 뒤 변수를 삭제하려면 블록에서 먼저 `setParameter`의 값을 `null`로 설정합니다.

### 회로 파일과 상주 모드

[회로 파일 규격과 저장 동작](file-format.md#회로-파일)을 참고합니다.

`litzsim serve`는 요청 한 줄마다 JSON 한 줄을 반환합니다. `ping`은 버전을, `new`는 빈 v37 문서와 revision을 반환합니다. 빈 회로를 파일로 만들려면 `{"op":"create","file":"circuit.litzsim"}`을 표준 입력에 한 줄로 보냅니다. 응답의 `revision`으로 편집을 시작합니다. 성공한 `apply`, `undo`, `redo` 응답에는 `document`, `receipt`, 같은 revision의 `layout`이 함께 들어갑니다. 실패 응답의 `error` 객체에는 `code`와 `message`가 들어갑니다. 편집과 파일 요청의 필드는 다음과 같습니다.

상주의 `inspect`, `layout`, `apply`에는 같은 필드 목록을 선택 문자열 `only`로 보낼 수 있습니다. 이 세 요청과 `undo`, `redo`, `preview`, `copy`, `paste`, `labelRenameMerges`, `sourcePreview`에 `in`으로 정의 이름을 보내면 정의 안을 대상으로 삼습니다. `document`와 리비전은 파일 전체의 값을 보냅니다. 예를 들어 `{"op":"inspect","file":"circuit.litzsim","only":"signalFlow"}`로 신호 흐름을 조회합니다. `expectedDiskRevision`이 맞아 다시 읽을 필요가 없는 경우에는 `{"ok":true,"unchanged":true}`가 돌아옵니다.

| `op` | 필드 |
| --- | --- |
| `inspect` | `file` 또는 `document`. 파일 조회에서 `expectedDiskRevision`이 현재 파일과 같으면 `{"ok":true,"unchanged":true}` |
| `parts` | 추가 필드 없음. CLI `litzsim parts`와 같은 부품 목록을 반환 |
| `functions` | 추가 필드 없음. CLI `litzsim functions`와 같은 함수·상수 목록을 반환 |
| `layout` | `file` 또는 `document` |
| `copy` | `document`, `partIds` 배열, 선택 `documentId`(파일을 구별하는 임의의 문자열). 응답의 `text`는 직렬화한 조각입니다. |
| `subcircuitBundle` | `file` 또는 `document`, 정의 이름 `name`. 응답의 `bundle`을 `apply`의 `importSubcircuit` 연산에 `source`, 선택 `replace`와 함께 넘깁니다. |
| `prepareSubcircuitImport` | 대상 `file`과 현재 `document`, `sourceFile`, 정의 이름 `name`, 선택 `replace`. 기록된 출처를 다시 가져올 때는 `replace: true`와 함께 `sourceFile`을 생략합니다. 응답의 `operation`을 `apply`에 넘기면 대상을 갱신합니다. |
| `paste` | `document`, `expectedRevision`, 조각 문자열 `text`, 선택 `grid`·`documentId`·`clocks`. 배치의 `paste`와 같은 연산을 적용해 `document`, `receipt`, `layout`을 반환합니다. |
| `apply` | `document`, `expectedRevision`, `ops` |
| `undo` | `document`, `expectedAfter`, `expectedBefore`, `previous`(편집 전 문서), 선택 `in`(복원한 문서에서 도면을 받을 서브회로 정의 이름) |
| `redo` | `document`, `expectedBefore`, `expectedAfter`, `next`(편집 후 문서), 선택 `in`(복원한 문서에서 도면을 받을 서브회로 정의 이름) |
| `preview` | `file` 또는 `document`, `expectedRevision`, `ops`(`setVariable`, `setParameter`, 두 간격의 `setSimulation` 초안) |
| `labelRenameMerges` | `document`, 기준 라벨 `partId`, 새 이름 `text`. 새 이름으로 다른 라벨 그룹에 합류하는지 `merges`로 반환합니다. |
| `save` | `file`, `document`, 기존 파일의 `expectedDiskRevision`. revision을 생략하면 신규 저장을 요청합니다. |

### 회로 조각

클립보드에는 `format: "litzsim-fragment"`와 `version`을 가진 JSON 객체를 텍스트로 넣습니다. `parts`는 조각 안의 소자 ID를 키로 하고, 값의 `part`에는 회로 파일과 같은 소자 설정(`type`, `parameters`, 선택 `record`), `placement`에는 원래 `x`, `y`, 선택 `rotation`·`mirror`가 들어갑니다. `nets`에는 복사된 소자의 단자만 모은 배열을 네트별로 넣으며, 단자가 둘 이상 남는 네트만 보존합니다. 현재 복사하는 조각은 v6입니다. 아래처럼 고정 경로가 없는 v1 조각도 읽고 붙인 위치에서 자동 배선합니다.

v6의 선택 필드 `variables`는 선택한 소자와 블록에 지정한 식이 쓰는 변수의 원문을, `subcircuits`는 블록 정의와 그 하위 정의를 담습니다. 정의의 출처 파일 정보는 제외합니다. v1~v5 조각은 붙일 도면에 필요한 변수와 파일에 필요한 정의가 있어야 합니다.

- 붙일 도면의 동명 변수를 우선하고, 없는 변수와 그 수식에 필요한 변수를 추가합니다. 수식이 달라도 계산값이 같으면 알리지 않습니다. 새 변수 또는 값 차이는 `receipt.notices`의 `kind: "pasteVariable"`에서 `targetId`, `created`, `value`와 값이 다를 때의 `copiedValue`로 확인합니다. 단위를 알면 `unit`도 있습니다.
- 같은 `documentId`를 보내면 파일에 남아 있는 현재 정의를 씁니다. 다른 파일이거나 식별자가 없으면 배치와 하위 정의까지 비교합니다. 이름이 같고 내용이 다르면 `Load_2`처럼 이름을 바꿔 가져옵니다. 같은 사본은 다시 만드지 않습니다. 가져온 정의의 알림은 `kind: "pasteDefinition"`, 원래 이름은 `copiedName`, 붙인 이름은 `targetId`입니다. 조각 전체가 한 번에 적용되며 순환이나 쓸 수 없는 변수 등으로 거절되면 아무것도 바뀌지 않습니다.

정의 이름이나 현재 정의 때문에 블록 모양이 바뀌면 붙이는 도면과 가져오는 정의 안에서 옮겨진 단자가 있는 블록에 닿는 고정선과 배선을 막은 고정선만 자동 배선으로 돌립니다. 상위 정의는 경로를 정리한 뒤 기존 사본과 비교합니다. `receipt.notices`의 `pasteRoute`는 자동으로 바뀐 네트를, `pasteRouteFailed`는 그리지 못한 단자 쌍을 나타냅니다. 후자는 `layout.issues`에 `routeFailed`로 남고 `nets`의 연결과 해석은 유지됩니다. 다시 열 때 오류가 되는 잘못된 경로가 남으면 붙이기 전체를 거절합니다.

v2부터 고정 네트를 복사한 조각에서 `routes`의 키는 조각의 `nets` 배열에서 0부터 센 순번입니다. 모든 단자를 복사한 네트만 트리를 담습니다. 붙일 때 새 소자 ID로 단자 키를 바꾸고 소자와 같은 거리만큼 경로를 옮깁니다. 단자 일부만 복사해 두 개 이상 남은 고정 네트는 `partialNets`에 순번을 적습니다. 이 네트는 자동 배선하며 `receipt.notices`에 새 네트 ID와 이유를 표시합니다.

```json
{
  "format": "litzsim-fragment",
  "version": 1,
  "parts": {
    "R1": {
      "part": { "type": "resistor", "parameters": { "resistance_ohm": 1000 } },
      "placement": { "x": 4, "y": 1 }
    }
  },
  "nets": []
}
```

붙여넣기는 `add`와 같은 번호 규칙으로 소자 ID를 만들고 조각 내부의 단자를 새 ID에 연결합니다. 네트 라벨의 `text`를 유지하므로 같은 이름으로 배선된 라벨과 해석 연결을 공유합니다. 샘플러나 PI가 따르는 PWM을 함께 복사하면 새 PWM ID를 사용합니다. PWM이 블록 안에 있으면 그 블록을 함께 복사했을 때 새 블록 ID를 사용합니다.

v3부터 선택 밖의 PWM을 따르는 조각은 복사한 자리를 `origin`(`documentId`, 정의 이름 `definition`)에 담습니다. v6에서는 변수나 정의가 있는 조각에도 이 정보를 넣습니다. 같은 도면에 붙이면 원래 PWM을 계속 따릅니다. 이때 `copy`와 `paste`에 같은 `documentId`를 보내야 같은 파일로 인정합니다. 다른 도면이나 다른 파일에 붙이거나 `documentId`를 모르면, 이름이 같은 PWM이 있어도 자동으로 잇지 않고 `reason: "clockPasteTarget"`으로 거절합니다. PWM도 함께 복사하거나 `"clocks":{"PWM1":"PWM2"}`처럼 이 도면에서 따를 PWM을 지정합니다.

## CLI로 회로 해석하기

`litzsim run FILE OUT`은 RC·RLC·벅 등의 과도응답을 계산하고 지정한 새 파일에 원본 파형을 저장합니다. `OUT`은 소문자 `.litzwave`로 끝나야 합니다. 다른 이름을 지정하면 파일을 쓰지 않고 오류 메시지에 올바른 이름을 제안합니다.

성공 응답에는 출력 경로 `waveFile`, 행 수, 채널 이름과 단위, 종료 시각, 해석 경고 `warnings`, 적용 해석 간격 `integrationStep.applied_s`, [한계에 걸린 블록](runs.md#실행-기록) `limits`, [기록 방식](runs.md#실행-기록) `recording`, 해석에 사용한 실행 파일의 버전과 SHA-256 `build`가 들어 있습니다. `recording`과 `build`는 파형 파일에 들어가지 않으므로 필요하면 응답을 함께 보관하세요. 각 소자 채널에는 기록을 만든 소자의 `partPath`도 포함됩니다. 출력 경로는 하드 링크를 지원하는 파일시스템의 기존 폴더에 지정합니다. 기존 파일은 보존합니다.

[RC 실행과 측정 예제](../../README.md#rc-실행과-측정)를 참고합니다.

주기 사건을 예약하는 블록은 실행 전에 주파수(Hz)와 종료 시각(s)을 곱해 예상 사건 수를 계산합니다. 한 블록이라도 **10억 회를 넘으면** 실행을 거절합니다. 오류에 표시된 블록의 주파수를 낮추세요. 종료 시각을 직접 설정했다면 그 값을 줄여도 됩니다. AC 스윕에서 측정 창이 너무 길면 시작 주파수를 높여 보세요. 파일을 열거나 편집할 때는 이 제한을 적용하지 않습니다.

- PWM과 캐리어, 주기 경계를 예약하는 사인 전원의 위상 출력, 샘플러와 고정 계산 시계가 대상입니다. 가변 주파수·위상천이 PWM은 실행 중 신호로 주파수가 정해지므로 최고 주파수만으로 실행을 거절하지 않습니다. 최저 주파수(`minFrequency_Hz`)로 계산해도 10억 회를 넘으면 거절합니다.
- 한 주기에 전환이 여러 번 있어도 한 번으로 셉니다. PWM이나 입력 시계를 따르는 블록은 원래 시계에서 검사합니다. 여러 블록의 횟수를 합산하지 않습니다.
- 변수와 수식은 계산한 값을 쓰고 스윕은 각 점에서 검사합니다. 예를 들어 20 GHz로 4 µs를 해석하면 8만 회입니다.

기본 해석은 배정밀도(f64)로 스위치의 온 저항 10 µΩ과 오프 저항 10 MΩ을 적용합니다. 차단 상태에도 누설 전류가 흐르므로 DCM은 전류의 정확한 영점 대신 게이트와 정류 경로가 함께 차단되는 구간으로 판독합니다.

모든 회로를 TR-BDF2로 적분합니다. 해석 간격마다 앞 (2−√2)배(약 0.586배)를 사다리꼴로, 나머지를 2차 후진 차분(BDF2)으로 풉니다. 두 단계는 같은 행렬을 씁니다. 스위치·다이오드 전환, 시간 함수·PWM·비교기·샘플러·로컬 시계 블록에서 온 신호 전원 지령의 계단, 가변 저항 값의 변화, 시각 0에서는 영향받는 전기 묶음만 적용 해석 간격(`integrationStep.applied_s`) 하나 동안 후진 오일러로 다시 시작합니다. 전기 묶음은 접지와 이상 전압원(직류·사인·신호 입력 전압원)이 고정한 노드에서 나뉘므로, 한 묶음의 전환이 공통 전원 건너편 묶음의 적분을 바꾸지 않습니다. 출력 격자나 제어 시각이 재시작 구간을 나눠도 이 기간은 유지됩니다. 전환은 끝점의 부호 변화가 있는 구간에서 보간과 이분을 섞어 시각을 좁힙니다. 다이오드와 몸체 다이오드가 꺼지는 시각은 적용 해석 간격의 1/1000과 0.25 ps 중 작은 값까지 좁힙니다. 켜지는 시각과 전기 센서가 있는 제어의 비교기 전환은 적용 해석 간격의 1/1000 이하까지 좁힙니다. 내부 저항이 0인 정현파 전원 양단의 전압 센서를 상수와 직접 비교할 때는 해석 구간 안에 전압의 마루나 골이 있는 경우에만 0.25 ps 이하까지 더 좁힙니다. 전기 센서가 없는 제어의 비교기 전환도 0.25 ps 이하까지 좁힙니다. 한 스텝 안에서 전환 후 되돌아오면 놓칠 수 있습니다.

### 사양 변수로 예제 조정하기

사본에서 `setVariable`로 사양을 바꾸거나 [운전점 일괄 실행](#운전점-일괄-실행)으로 원본을 유지한 채 비교하세요. 전압은 V, 전력은 W, 주파수는 Hz로 입력합니다. `inspect --json --only resolvedParameters`로 계산된 소자값을 확인할 수 있습니다.

| 예제 | 사양을 바꾸면 | 실행할 때 확인할 점 |
| --- | --- | --- |
| [개루프 벅](../../examples/buck.litzsim) | 듀티는 `Vout/Vin`, 부하 저항은 `Vout^2/Pout`입니다. `fsw`는 PWM 주파수입니다. | 강압 조건에서 인덕터 전류가 연속으로 흐를 때의 식입니다. 경부하에서는 출력이 목표와 달라질 수 있습니다. |
| [불연속 전도 부스트](../../examples/boost-dcm.litzsim) | 입력 전압 `Vin`, 주파수 `fsw`, 듀티 `D`와 부하 저항 `Rload`(Ω)를 직접 정합니다. | 기본 60 µs는 `Vinit`(72 V)에서 시작하는 기동 구간입니다. 종료 시각을 늘려 아래 식과 정상상태 평균을 비교하세요. |
| [토템폴 PFC](../../examples/pfc.litzsim) | `VinRms`는 입력 실효값입니다. `Vref`는 링크 초기 전압과 지령, `Pout`은 전부하 전력입니다. 부하 저항은 `2*Vref^2/Pout`에서 `Vref^2/Pout`으로 바뀝니다. | 두 상이 초기 부하를 나눠 맡도록 전압 PI 적분 초깃값을 `Pout/(4*VinRms^2)`로 정합니다. `fsw`는 두 캐리어에 적용됩니다. |
| [CLLLC 충전](../../examples/clllc-current-loop.litzsim) | `Vin`은 버스와 충전된 스위치 커패시터의 초기 전압을 정합니다. 배터리 전압 `Vbat`과 `Pout`으로 전류 지령 `Pout/Vbat`을 계산합니다. | PI가 `fmin`과 `fmax` 사이에서 주파수를 조절합니다. 한계에 걸리면 목표 전류에 도달하지 못할 수 있습니다. 공진부 초기 상태는 고정입니다. |

인덕턴스와 커패시턴스, 제어기 이득은 새 사양에 맞춰 자동으로 바뀌지 않습니다. 주파수를 바꾸면 [해석 간격 안내](#해석-간격-안내)를 보고 해석·기록 간격도 조정하세요.

**부스트의 정상상태 출력**은 듀티와 부하에 따라 달라집니다. 매 주기 인덕터 전류가 0 A에 머무는 구간이 있는 불연속 도통에서, 손실과 출력 리플을 무시하면 다음 식으로 계산합니다. 기본값에서는 약 109.4 V입니다.

`Vout = Vin * (1 + sqrt(1 + 2*D^2*Rload/(L*fsw))) / 2`

승압비를 `M = Vout/Vin`으로 두면 다이오드가 도통하는 시간은 한 주기의 `D/(M-1)`입니다. `D + D/(M-1) = 1`이면 전류가 0 A에 머무는 구간이 사라지는 연속 도통 경계입니다. 목표 전압에서 듀티를 구할 때는 `D = sqrt(2*L*fsw*M*(M-1)/Rload)`를 쓰고 두 도통 시간의 합이 한 주기보다 짧은지 확인하세요.

### 운전점 일괄 실행

함께 보기 · [해석 간격을 줄여 가며 비교하기](compare-runs.md#해석-간격을-줄여-가며-비교하기) · [빠른 모델로 탐색하고 정밀 모델로 대조하기](compare-runs.md#빠른-모델로-탐색하고-정밀-모델로-대조하기)

`litzsim batch FILE --cases CASES.json [--expect REV] [--jobs N]`는 저장된 원본을 한 번 읽고 같은 초기조건에서 여러 운전점을 병렬로 실행합니다. 회로 파일과 실행 취소·다시 실행 이력은 그대로 둡니다. 한 조건만 시험할 때는 `cases`에 한 행을 넣고 `slopes`를 생략합니다.

동시에 실행할 조건 수는 기본적으로 논리 코어 수에서 1을 뺀 값이며 최소 1개입니다. `--jobs`에 양의 정수를 지정해 동시 실행 수를 제한할 수 있습니다. 예를 들어 `litzsim batch FILE --cases points.json --jobs 1`은 한 조건씩 실행합니다. 완료 순서와 관계없이 결과 표와 JSON 행은 입력 순서대로 나옵니다.

`--jobs`는 해당 명령에만 적용합니다. 화면이나 같은 `serve` 연결에서 시작한 작업은 여러 회로가 [동시 계산 한도](runs.md#여러-회로의-동시-계산)를 공유합니다. 상주 요청에서 `jobs`를 크게 지정해도 이 한도를 넘지 않습니다.

[RC 회로](../../examples/rc.litzsim)의 입력 전압을 4, 5, 6 V로 바꿔 0–5 ms의 커패시터 전압 평균을 비교해 봅니다. 다음 내용을 UTF-8 파일 `points.json`으로 저장합니다.

```json
{
  "version": 1,
  "targets": {"V": {"op": "setParameter", "id": "V1", "key": "voltage_V"}},
  "cases": [
    {"caseId": "low",  "values": {"V": 4}},
    {"caseId": "base", "values": {"V": 5}},
    {"caseId": "high", "values": {"V": 6}}
  ],
  "measures": [
    {"id": "avg", "channel": "VC_V", "stat": "average", "from_s": 0, "to_s": 0.005}
  ],
  "slopes": [
    {"measure": "avg", "axis": "V", "center": "base", "minus": "low", "plus": "high"}
  ]
}
```

```powershell
& {
    $file = "examples/rc.litzsim"
    $rev = (Invoke-LitzSim inspect $file --json --only revision).revision
    if (!$rev) { throw '회로 리비전이 없습니다.' }
    $result = Invoke-LitzSim batch $file --cases points.json --expect $rev
    $result.rows[1].measures.avg
    $result.rows[1].slopes[0].value
}
```

표준 오류에는 사람이 읽는 표가 나오고 표준 출력에는 JSON 한 개가 나옵니다. 중심 행의 기울기는 반올림 전 평균의 차이를 입력 전압 차이 2 V로 나눈 값입니다. 정착 여부는 파형에서 확인합니다.

- `--expect`에는 `inspect`의 문서 전체 `revision`을 씁니다. 불일치, 미지원 버전, 중복 ID·주소, 대상별 숫자 누락, 잘못된 목록 내 참조는 실행 전에 거절합니다.
- `targets`는 부품 파라미터 또는 기존 숫자 변수(예를 들어 `{"op":"setVariable","name":"k_total"}`)를 가리킵니다. s-수식 변수는 대상으로 지정할 수 없습니다. 고정 주파수 샘플러의 주파수와 위상은 `setParameter`의 `key`에 각각 `soc.frequency_Hz`와 `soc.phase_deg`를 씁니다. `Ki` 같은 숫자 변수를 지정하면 각 조건에서 `Gc`와 블록 계수를 다시 계산합니다. 각 행의 `values`에는 모든 대상에 숫자를 하나씩 줍니다. 정의 안의 값은 `"in":"CLLC"`처럼 정의 이름을 붙입니다. 같은 정의를 쓰는 블록이 함께 영향을 받습니다. 측정 채널에는 `X1/PI_out`처럼 사용처 경로를 씁니다.
- 공통 `simulation`에는 `stopTime_s`, `timeStep_s`, `outputStep_s`를 초 단위로 지정할 수 있습니다. 생략한 설정은 원본을 따릅니다. 각 행의 대상 값과 설정을 모두 적용한 뒤 검사합니다. `outputStep_s`를 지정하면 최종 `timeStep_s`의 양의 정수배여야 합니다. [CLLC 5점 예제의 gain.json](../spikes/2026-12-14-batch-cases.md)을 저장하면 `litzsim batch examples/cllc-switch.litzsim --cases gain.json`으로 두 축의 기울기를 구할 수 있습니다.
- `stat`은 [measure](runs.md)의 시간 가중 평균 `average`, 실효값 `rms`, 최솟값 `minimum`, 최댓값 `maximum`, 리플 `ripple` 중에서 고릅니다. 리플은 같은 구간의 최댓값에서 최솟값을 뺀 값입니다. `batch`는 지정한 구간 전체가 기록되어야 측정에 성공합니다.
- `slopes`에서 이웃의 `caseId`를 직접 지정합니다. 다른 입력은 같고 지정 축에서만 중심의 양쪽으로 같은 거리만큼 떨어져 있어야 합니다. 중심이나 이웃이 실패하면 해당 기울기의 `value`는 `null`이고 `reason`에 사유가 남습니다.

JSON의 `baseRevision`은 원본을 가리킵니다. 입력 순서대로 나온 `rows`에서 `caseId`, 요청값 `requested`, 적용값 `applied`, `status`(`completed` 또는 `failed`), `warnings`, `measures`, `slopes`를 확인합니다. 접수 전에는 `runId`와 `runDirectory`가 `null`입니다. 표를 반환하기 전에 정리된 행은 `runId`와 측정값을 유지하며 `runDirectory: null`, `runDirectoryReason: "pruned"`로 표시합니다. 표준 오류의 표에도 상태 옆에 `(pruned)`가 붙습니다. 실패한 행에는 `stage`(`candidate`, `admission`, `simulation`, `measurement`)와 `error`가 남습니다. 다음 조건도 계속 실행하며 일부라도 실패하면 표와 함께 `ok: false`를 반환하고 종료 코드는 0이 아닙니다. [조건별 실행 기록](runs.md#일괄-실행의-조건-기록)에서 후보와 파형을 다시 볼 수 있습니다.

#### 공통 구간 뒤 분기 실행

조건 목록 최상위에 `commonUntil_s`를 넣으면 그 시각까지 원본 값으로 한 번 계산한 뒤, 각 행의 값을 적용해 종료 시각까지 이어서 계산합니다. 생략하면 각 행의 값을 처음부터 적용합니다. 상주 모드에서도 `batchStart`의 `batch`에 같은 목록을 넣습니다.

다음 목록을 `loads.json`으로 저장하고 `litzsim batch examples/rc.litzsim --cases loads.json --jobs 2`를 실행합니다. 처음 2 ms는 1 kΩ으로 충전합니다. 이후 500 Ω, 1 kΩ, 1.5 kΩ일 때 2–5 ms의 전압 평균은 각각 약 4.8875 V, 4.7857 V, 4.7074 V입니다.

```json
{
  "version": 1,
  "commonUntil_s": 0.002,
  "targets": {"R": {"op": "setParameter", "id": "R1", "key": "resistance_ohm"}},
  "cases": [
    {"caseId": "0", "values": {"R": 500}},
    {"caseId": "1", "values": {"R": 1000}},
    {"caseId": "2", "values": {"R": 1500}}
  ],
  "measures": [
    {"id": "v", "channel": "VC_V", "stat": "average", "from_s": 0.002, "to_s": 0.005}
  ]
}
```

- 분기 시각은 공통 해석 설정을 적용한 뒤 0보다 크고 종료 시각보다 작은 적용 해석 격자점이어야 합니다. 저장 격자와 일치할 필요는 없습니다.
- 대상은 고정 저항의 `resistance_ohm` 또는 이 값에만 쓰이는 기존 변수(`setVariable`)입니다. 모든 사용처에서 저항값이 양의 유한수여야 합니다. 초기조건·제어·회로 구성과 해석·기록 설정은 모든 행이 공유합니다.
- 분기 시각의 왼쪽 값은 기존 저항으로 구합니다. 그 시각의 표본·제어 처리를 마치고 저항 변경과 전환을 함께 반영합니다. 같은 저항값을 지정하면 분기 때문에 행이 추가되지는 않습니다.
- 공통 해석이 실패하면 모든 갈래가 영향을 받습니다. 개별 조건의 실패나 중지는 다른 갈래에 영향을 주지 않습니다. [한 갈래 재실행](runs.md#일괄-실행의-조건-기록)에는 분기 전 원본과 해당 행의 목록을 사용합니다.

### 계단 응답

고정 주파수 PWM 하나로 제어하는 회로에서 지령이나 출력 양단의 저항 부하를 바꿔 봅니다. AC 주입 블록은 없어도 됩니다. 원본을 저장하지 않고 각 사본을 초기조건부터 실행합니다.

```powershell
& {
    $preview = Invoke-LitzSim step-response examples/buck-ac-sweep.litzsim --preview
    $preview
    if (!$preview.revision) { throw '미리보기 리비전이 없습니다.' }
    Invoke-LitzSim step-response examples/buck-ac-sweep.litzsim --expect $preview.revision
}
```

`--preview`는 `revision`, 루프별 지령·부하(`stimuli`), 출력(`outputs`), 보상기(`compensators`), 기본값과 제외 사유(`excluded`)를 보여 줍니다. 두 번째 명령은 40 ms에 REF를 2.5 → 2.75 V로 올리고 40 ms 더 관찰합니다. VC_V의 오버슈트는 약 10.18 mV, 정착 시간은 13.7 ms입니다.

부하를 바꾸면서 PI 조정 전후를 비교하려면 다음 내용을 UTF-8로 저장하고 `litzsim step-response FILE --request step.json --expect REV`를 실행합니다. `REV`는 미리보기의 리비전입니다.

```json
{
  "stimulus": {"kind":"resistance","id":"R1","after":5},
  "compareOps": [{"op":"setParameter","id":"PI","key":"ki","value":62.5}]
}
```

- 지령 시험은 상수와 계단 모두 `stimulus.kind`를 `reference`로 지정합니다. 계단 지령 블록(`step`)은 `before`와 `after`를 기본값으로 씁니다. 변수는 계산한 값을 씁니다. `stimulus.before`와 `stimulus.after`로 덮어쓸 수 있습니다. 두 값은 달라야 합니다. 블록의 `stepTime_s`는 무시하고 `start_s`를 PWM 경계에 맞춘 시각에 한 번만 바꿉니다. 부하 시험에서는 블록의 `after`를 전 구간에 유지합니다. 이 값이 0이면 상대 허용대를 정할 수 없어 부하 시험을 제외합니다.
- 상수 지령은 기본 +10%이고, 0이면 `after`가 필요합니다. 저항은 기본 절반입니다. 기본 선택이 없으면 `sum`, `stimulus.id`, `channel`을 지정합니다. 보상기가 여럿이면 `blockId`, 정의 안의 편집이면 `in`에 정의 이름을 줍니다. `compareOps`를 빼면 현재 회로만 실행합니다.
- `start_s`와 `duration_s`는 각각 종료 시각과 40 ms 중 긴 쪽이 기본이며 PWM 경계까지 올립니다. `tolerance`는 지령 변화량 또는 부하 시험의 유지 목표 절댓값에 대한 비율입니다(기본 0.02). `target ± band`가 허용대입니다.
- 표준 오류에서 전 → 후를 비교합니다. 표준 출력 JSON의 `under`, `over`, `peak`는 출력 단위이고 `peak_s`, `settled_s`는 실제 계단 시각 `start_s`부터 잰 초입니다. 주기 평균이 끝까지 10주기 이상 허용대에 머문 첫 시각이 정착 시간입니다. 미정착이면 `null`입니다. 적용할 때는 `applyOps`와 해당하는 `in`만 사용합니다.
- [상주 요청과 그래프 데이터](runs.md#계단-응답-실행)에서 진행·중지와 경고를 확인합니다.

### AC 스윕 대상과 실행 사본

`ac-target`은 PI나 신호선을 골라 해석 전에 주입 위치와 나눗셈을 확인합니다. 원본 파일은 그대로 둡니다.

```powershell
& {
    Invoke-LitzSim ac-target examples/buck-ac-sweep.litzsim --block PI
    Invoke-LitzSim ac-target examples/buck-analog-open-loop.litzsim --net command
    Invoke-LitzSim ac-target examples/buck-ac-sweep.litzsim --block PI --output L1_A --reference PI_out --copy
    Invoke-LitzSim ac-target examples/clllc-current-loop.litzsim --block PI
}
```

- `--block`에는 PI 사용처 경로를 줍니다. 예를 들어 `cllc-stage.litzsim`에서는 `X1/PI`입니다. `--net`은 연결 이름, `--pin`은 `부품.단자`입니다. 보내는 단자는 분기 전체에, 받는 단자는 해당 가지에 신호를 주입합니다. `--inject-at`으로 단자를 바꿀 수 있습니다.
- `selection.site`의 `from`과 `to`는 라벨 양끝을 포함한 원래 단자입니다. `reused`는 재사용한 주입 블록 ID이며 새로 넣으면 `null`입니다. 기존 주입 뒤에 여러 입력이 있으면 선택한 입력 앞에만 새로 넣습니다. 관측용 프로브는 입력 수에 포함하지 않습니다. PI를 고르면 귀환 센서 바로 뒤의 기존 주입을 재사용하고 프로브는 원래 연결에 둡니다.
- `sites`에서 다른 위치를 고릅니다. `recommendedMax_Hz`는 경로에서 가장 느린 표본·갱신·스위칭 주파수의 1/10입니다.
- `selection.paths`에는 제안된 루프 이득(`loopGain`), 전력단(`plant`), 보상기(`compensator`)별로 도면에 표시할 길이 있습니다. 예를 들어 폐루프 벅의 `paths.compensator`는 `{"segments":[["ERR.out","PI.in"],["PI.out","PWM.duty"]],"complete":true}`입니다. 루프 이득은 주입 후단에서 전단까지 한 바퀴, 전력단과 보상기는 분모에서 분자까지 이어집니다. 각 쌍은 원본에서 신호가 지나가는 순서대로 나열한 한 연결의 두 단자입니다. 라벨 양쪽은 별도 쌍으로 나누며 서브회로 안에서는 `X1/PI.out`처럼 사용처 경로를 붙입니다. 직접 선택(`custom`)과 개루프 출력(`output`)에는 길을 제공하지 않습니다.
- `complete`가 `false`이면 확인된 구간만 표시합니다. 예를 들어 여러 스위치를 구동하면 변조기 입력까지만 보여 줍니다. 전력 배선은 단일 스위치 벅에서 인덕터를 거쳐 측정점까지 한 길로 이어질 때만 포함합니다. 길을 정할 수 없으면 `segments`가 비어 있을 수 있으며 측정 가능 여부와 측정값에는 영향을 주지 않습니다.
- `responses`와 `selected`의 식은 `sign × output ÷ reference`입니다. PI의 기본 응답(`defaultResponse`)은 루프 이득(`loopGain`, −주입 전단 ÷ 주입 후단)입니다. 같은 귀환 쪽 주입으로 전력단(`plant`, 출력 ÷ 조작량), 보상기(`compensator`, 조작량 ÷ 오차)도 정합니다. PI 출력과 비교기 사이에 전력단 귀환이 합류하면 `selection.feedbackMerge`에 합류 블록 ID가 나오고 루프 이득만 제시합니다. 분자와 분모는 직접 고를 수 있습니다(`custom`). 개루프 벅의 지령선은 출력 전압 ÷ 주입 후단 듀티(`output`)입니다. 경로를 특정하지 못하면 신호선을 골라 직접 지정합니다.
- `signals`의 키가 `--output`과 `--reference`에 쓸 채널입니다. 각 항목은 원본의 표시 단자(`pin`, `returnPin`), 종류, 단위와 원래 기록 여부를 담습니다. 듀티는 0–1, CLLLC 주파수 지령은 Hz, 위상천이 PWM의 위상 지령(`phase`, `phase3`–`phase6`)은 도(°, `deg`)입니다. 기록이 꺼져 있어도 고를 수 있습니다.
- 위상천이 PWM의 조작량은 `frequency`와 그 블록의 `legs`에 있는 모든 위상 입력입니다. `--pin PWM.phase3`은 셋째 레그에만 주입합니다. 두 레그를 함께 옮기려면 공통 지령을 내보내는 단자를 `--pin`에 줍니다. `--block`으로 고른 PI가 `frequency`나 `phase` 없이 셋째 이후 위상을 둘 이상 움직이면 `ambiguousCommand`로 거절합니다. [고르는 위치에 따라 달라지는 주입](editor.md#위상천이-pwm의-위상에-주입하기)
- 주입 지점이 분모와 분자 사이에 있으면 `error.reason`이 `injectionBetween`입니다. 신호 프로브를 분자나 분모로 고르면 실행 사본에서 그 신호를 보내는 단자로 판정합니다. `error.expected`에 제안된 주입 후단 채널을 분모로 선택하세요.
- `sampleAt`은 지령을 읽는 대상 단자입니다. 이 채널을 분모나 분자로 고르면 실제 읽은 값이 유지되는 구간을 적분합니다. 유지값을 관측할 수 없으면 `responseUnavailable`로 실패합니다.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $plan = Invoke-LitzSim ac-target examples/buck-dual-loop.litzsim --block PI_I --copy
    if (!$plan.sweep -or !$plan.selection.injection) { throw '실행 사본이나 주입 위치가 없습니다.' }
    $json = ConvertTo-Json -InputObject $plan.sweep -Depth 100
    $inner = New-Item -ItemType File -Path inner.litzsim -Value $json
    Invoke-LitzSim ac-sweep $inner.FullName --inject $plan.selection.injection --loop
}
```

`--copy`는 `sweep`에 주입과 필요한 기록을 켠 실행용 회로를 반환합니다. 새 파일 이름을 사용하세요. 이중 루프의 안쪽은 `heldCommand`로 고정할 위치를 먼저 확인합니다. 사본을 만들 때만 원본을 기동해 [튜닝 사본](#pi-튜닝-사본)과 같은 방식으로 마지막 40주기 평균을 구합니다. `operatingPoint.value`가 고정값이며 `heldChannel`은 사본의 고정 지령 채널입니다. 바깥 PI를 고르면 안쪽 루프를 유지합니다.

상주 모드에서는 `op`에 `acTarget` 또는 사본을 포함하는 `acTargetCopy`를 넣고 `document`와 `target`을 보냅니다. 예를 들어 `target`은 `{"blockId":"PI","output":"L1_A","reference":"PI_out"}`입니다. `blockId`, `pin`, `net` 중 하나를 지정하고 필요할 때 `injectAt`으로 위치를 바꿉니다.

### 한 번 측정하고 응답 바꾸기

`ac-sweep`에 [대상 선택](#ac-스윕-대상과-실행-사본)과 같은 `--block`, `--pin`, `--net` 중 하나를 줍니다. 필요하면 `--inject-at`으로 주입 위치를, `--output`과 `--reference`로 처음 볼 응답을 정합니다. 실행 사본은 자동으로 만들고 결과는 원본에 연결합니다.

```powershell
& {
    $file = "examples/buck-ac-sweep.litzsim"
    $loop = Invoke-LitzSim ac-sweep $file --block PI --points 21
    $loop.selection.responses
    $id = $loop.sweepId
    if (!$id) { throw '저장된 스윕 ID가 없습니다.' }
    $plant = (Invoke-LitzSim ac-response $file --sweep $id --output VC_V --reference PI_out).sweep
    if (!$plant.rows) { throw '플랜트 응답에 측정점이 없습니다.' }
    $comp = (Invoke-LitzSim ac-response $file --sweep $id --output PI_out --reference ERR_out).sweep
    $plant.rows[0]
    $comp.summary
}
```

- `--points N`은 양 끝을 포함합니다. 두 끝이 같으면 한 점이고 범위가 있으면 2~10,000점입니다. 기본은 21점입니다. 코어가 대역별로 정수 주기가 들어가는 주파수를 고르므로 중간 간격은 조금씩 다릅니다.
- `ac-response`는 [저장한 성분](runs.md#ac-스윕-요약)으로 다른 쌍을 계산합니다. `selection.signals`에서 분모와 분자를 고릅니다. 부호는 제시된 식을 따르고 직접 고른 쌍은 +1입니다. `--sign -1` 또는 `--sign 1`로 바꿀 수 있습니다. 제시된 루프 이득에서만 안정 여유를 구합니다. `injectionBetween`이면 `expected`의 주입 후단 채널을 분모로 쓰세요.
- 정착과 크기 비교는 처음에 요청한 응답으로 결정합니다. 생략하면 루프가 있는 자리에서는 루프 이득을 씁니다. 다른 쌍은 저장한 네 성분으로 다시 판정합니다. 응답을 바꾼 뒤 이유가 붙으면 그 쌍으로 다시 측정하세요.
- PWM 입력에 직접 주입하면 각 주기의 읽기 시각부터 다음 갱신까지 듀티·주파수·위상을 유지해 기본파를 구합니다. 같은 선의 신호 프로브도 같습니다. `sampleAt`은 값을 읽은 단자입니다. 센서처럼 떨어진 곳에 주입하면 연속 지령에 대한 응답에 다음 읽기까지의 지연이 들어갑니다. 유지 성분이 필요한데 구할 수 없으면 `responseUnavailable`입니다.
- 가변 주파수·위상 지령은 직류와 주입 톤들을 제외한 잔차에 대한 신호비 `commandSnr_dB`가 13 dB 미만이면 `weakCommand`로 알립니다. 직접 주입한 지령은 각 부호에서 실제 읽은 시각과 유지 길이로 잔차를 구합니다. 디지털 PWM의 ISR 내부에는 직접 주입할 수 없습니다.
- PWM 지령선에 붙인 신호 프로브를 분모나 분자로 선택해도 같은 선의 지령 채널과 같은 경고가 나옵니다. `selection.signals`에는 프로브 이름과 단자가 유지되고, `commandSnr_dB`가 있으면 프로브 이름으로 값을 찾을 수 있습니다.

### AC 스윕

[폐루프 벅 예제](../../examples/buck-ac-sweep.litzsim)는 전압 센서와 샘플러 사이에 [AC 주입](control.md#ac-주입) 블록 `INJ`가 있습니다. `ZOH_V`는 PWM 주기가 시작될 때마다 전압을 읽습니다. `fsw`를 바꾸면 스위칭 주파수와 표본 주파수가 함께 바뀝니다. 기본 실행에서는 기동 후 피크를 정하고 필요한 점만 정착 시간을 늘려 다시 측정합니다.

```powershell
litzsim ac-sweep examples/buck-ac-sweep.litzsim --inject INJ --loop
```

이 예제는 기본 100 Hz~1 kHz에서 21점을 측정합니다. `--loop`는 주입 전단 신호를 주입 후단 신호로 나눈 뒤 부호를 바꿉니다. `--output CHANNEL`은 분자로 지정한 신호를 주입 후단 신호로 나눕니다. 분모를 바꾸려면 `--input CHANNEL`을 줍니다.

- `--from-hz` 기본은 100 Hz입니다. 상한이 100 Hz 이하면 상한의 1/10에서 시작합니다. `--to-hz` 기본은 [기준 주파수](control.md#ac-주입)의 1/10이며 절반 미만까지 지정할 수 있습니다. 권장 대역을 넘으면 `aboveRecommendedBand`가 붙습니다.
- `--peak`은 신호 단위의 양수로 지정하는 주입 크기의 기준값입니다. 생략하면 기동 끝의 평균 절댓값의 0.4%를 씁니다. 평균 절댓값이 10⁻⁹ 이하이거나 실효값의 1% 이하면 `peakRequired`입니다. 실제 톤별 피크는 `rows[].peak`에서 확인합니다.
- 한 해석 스텝에서 같은 비교기가 5,000회 전환되면 스윕을 중단하고 `state`에 `failed`, `error.code`에 `comparatorChatter`를 남깁니다. 주입 크기를 줄이거나 `error.targetId`에 나온 비교기의 히스테리시스와 샘플링을 확인하세요.
- `--jobs`로 병렬 계산 수를 제한합니다. 기본은 일괄 실행의 기본값과 8 중 작은 값입니다. 정착한 상태를 복제해 고주파부터 측정한 뒤 저주파를 측정합니다. 기동과 대기, 측정 창은 자동으로 정합니다. 회로 종료 시각까지 기동하고 선택 신호와 모든 커패시터 전압의 변화가 충분히 작아졌는지 확인합니다. 해석 중 스위칭 전후의 값은 사용자 기록 간격과 무관하게 모두 적분합니다.
- 종료 뒤 계단·램프·시간 스위치가 측정에 겹치면 `operatingPointChange`로 실패합니다. `error.targetId`에서 부품을, `error.actual`에서 전환 또는 램프 시작 시각(초)을 확인하세요. 변경 후 충분히 정착하도록 회로 종료 시각을 늘리세요. 수식의 `t`로 만든 변화는 미리 검출할 수 없습니다.
- `state`가 `blocked`이면 `reasons`와 `operating`, 기동 파형 `event.trace`를 확인하세요. `periodic`이면 `operating.period_s`와 `operating.loads`에 나온 후보로 부하를 고정하거나 `--measure-periodic`으로 변동을 유지할 수 있습니다. 변동을 유지하면 모든 점에 `periodic`이 붙습니다. `operating.periodicAvailable`이 false이면 주기가 20 ms를 넘거나 여러 주기가 맞지 않거나 반복을 확인하지 못해 변동을 유지한 채 측정할 수 없습니다. 후보가 있으면 `--fix-load RLOAD.r=5`처럼 한 값을 지정하세요. 사인 전원과 PWM 구동의 주기가 0.5 ms 미만이면 외부 주기 비교에서 제외합니다. 측정 창은 검출한 주기의 정수배를 씁니다.

```powershell
& {
    Invoke-LitzSim ac-sweep examples/digital-pwm-buck.litzsim --block PI_V --fix-load RLOAD.r=5
    Invoke-LitzSim ac-sweep examples/clllc-current-loop.litzsim --block PI
}
```

**교차와 여유 읽기**

`rows`는 주파수 순의 격자이고 `extra`는 별도로 측정한 단일톤입니다. `gain_dB`와 `phase_deg`, 분모와 분자의 피크 `referenceAmplitude`와 `responseAmplitude`를 읽습니다. `status`가 `failed`이면 `error.code`를 확인하세요. 점별 파형은 저장하지 않습니다.

- 기동에서 `unsettled`로 보류되고 `operating.projectedDrift`가 0.01 이상이면 현재 기울기로 측정하는 동안 1% 이상 변할 것으로 추정됩니다. 정전류 충전처럼 기울기가 일정하다면 종료 시각만 늘려도 해결되지 않을 수 있습니다. 동작점을 확인하거나 측정할 저주파 범위를 줄이세요.
- `reasons`의 `unsettled`는 두 창의 차이, `amplitude`는 주입 크기 의존성이나 전도 변화, `limit`은 한계 접촉을 뜻합니다. `warnings`에 `gridSensitivity`도 있으면 해석 간격에 비해 지령 변화가 작습니다. 간격을 줄여 다시 확인하세요.
- `crossings`의 `kind`가 `gain`이면 0 dB 교차의 위상 여유, `phase`이면 −180°에 360°의 정수배를 더한 모든 위상 교차의 이득 여유입니다. `estimated`는 격자 추정이고 `confirmed`는 별도 측정으로 확인한 값입니다. `range`는 `range_Hz`로만 좁힌 결과입니다. `pointIds`로 근거를 찾습니다.
- `direction`은 주파수가 증가할 때 교차하는 축의 방향입니다. 이득이 내려가면(`falling`) 위상 여유는 가장 가까운 −180° + 360° × k에서 측정한 각도 차이(−180° 초과, 180° 이하)입니다. 이득이 올라가면(`rising`) 그 차이의 절댓값을 씁니다. 접점 등에서 방향을 정하지 못하면 null이며 위상 여유의 부호를 유지합니다. 그래프는 각 구간의 첫 실측 위상부터 이어 그립니다.
- `summary.gainMarginForDecrease`가 true이면 선택한 이득 여유는 **이득을 낮출 때**의 거리입니다. 위상 교차 중 이득이 0 dB에 가장 가까운 지점을 고릅니다. 이득 여유가 양수이고 그 지점의 이득이 0 dB보다 크면 교차 방향에 관계없이 true입니다. 이득 여유가 없거나 미확인이면 null입니다.
- `summary`에서 `phaseMarginStatus`와 `gainMarginStatus`를 각각 확인합니다. `confirmed`와 `range`는 각 종류에서 가장 작은 여유에 대응합니다. `unchecked`는 미확인, `none`은 측정 범위에 교차 없음, `notApplicable`은 적용 대상이 아님을 뜻합니다. 중지해도 확인을 마친 교차는 남습니다.

### PI 응답 지도

`litzsim tuning-map examples/buck-dual-loop.litzsim --block PI_I`로 안쪽 전류 PI를 측정합니다. 바깥 전압 PI는 `PI_V`로 지정합니다. [튜닝 사본](#pi-튜닝-사본)에서 고른 루프의 기본 계단을 먼저 실행합니다. 기동이 끝나지 않았거나 관찰 중 정착하지 않거나 실행에 실패하면 `unsettledBaseline`과 `before`를 확인하세요. 이때 스윕과 후보 실행은 생략합니다.

조정 전 여유는 `measured`에서 직접 확인한 값입니다. 각 후보의 `summary.basis`가 `estimated`이면 측정점과 추가 측정점을 이용해 계산한 예상입니다. 같은 계수에서도 점 사이의 보간 오차가 남을 수 있습니다. 여유는 복소 평면의 −1까지 이득이나 위상을 얼마나 바꿔야 하는지 나타냅니다. 정착한 실측의 이득 여유는 음수가 되지 않습니다. 위상 교차 중 이득이 0 dB보다 큰 곳에서 하강 횟수에서 상승 횟수를 뺀 값을 기준으로 삼습니다. 예상과 응답 지도에서 이 값이 기준과 달라지면 이득 여유를 음수로 표시합니다. 운전점이 `periodic` 또는 `limit`이면 실측과 예상 모두 하강이 상승보다 많을 때만 음수로 표시합니다.

측정 범위 밖의 교차는 알 수 없습니다. 시작 위상이 −180° 부근이면 작은 위상 차이로도 첫 교차가 범위를 벗어날 수 있습니다. 개루프의 불안정 극 수가 달라지는 편집에도 같은 기준을 적용해 안정을 판단할 수 없습니다. 계수를 적용하고 다시 측정해 정착과 주파수 응답을 확인하세요.

- 기본 스윕은 기준 주파수의 1/500과 100 Hz 중 큰 값에서 시작하되 시작점은 기준의 1/20 이하입니다. 끝은 기준의 1/10입니다. 나머지는 [AC 스윕](#ac-스윕) 기본값을 따릅니다.
- 기본 3×3은 주파수를 약 2배씩 띄우고 위상 여유는 45·60·75°를 우선합니다. 가운데 열의 기준은 원래 루프에서 위상 여유가 가장 작은 교차 주파수입니다. 교차가 없으면 이득이 0 dB에 가장 가까운 유효점을 씁니다. 대역 끝에서는 중심을 안쪽으로 옮깁니다.
- 기준 주파수의 1/10 이하에서 경고·실패 없는 측정점과 그 사이의 로그 보간값을 씁니다. 측정 공백은 건너뛰어 보간하지 않습니다. 주파수는 가능한 한 유효 숫자 두 자리로 반올림합니다. 반올림한 값이 대역 안의 측정 공백에 걸리면 세 자리까지 시도합니다. 선택한 값으로 PI를 풉니다. 응답의 `frequencies_Hz`와 `phaseMargins_deg`가 실제 목표입니다. 직접 입력한 축은 순서와 값을 유지합니다.
- Kp나 Ki가 음수가 되는 칸이 한두 개면 범위를 유지하고 사유를 표시합니다. 세 칸 이상이면 중심을 옮겨 보고, 같은 간격에서 45·60·75°로 일곱 칸을 채우기 어려우면 가능한 공통 범위에 여유를 맞춥니다. 그래도 세 칸 이상 비면 경고 없는 이웃 측정점 사이에서 주파수 간격을 더 줄여 아홉 칸을 채울 수 있는지 확인합니다. 예를 들어 단일 벅은 기본 대역에서 100·200·400 Hz와 90·105·120°를 쓰고, 380~680 Hz로 스윕하면 45·60·75°로 아홉 칸을 계산할 수 있습니다. 보간해도 세 열을 만들 수 없으면 유효한 열만 반환합니다.
- `--request FILE`은 UTF-8 JSON 객체입니다. 아래는 3×3 예입니다. `jobs`는 스윕과 칸의 최대 병렬 계산 수입니다. 기본은 논리 CPU 수에서 1을 뺀 값이며 최소 1입니다. 한 지도는 최대 100칸입니다.

```json
{"frequencies_Hz":[4000,4500,5000],"phaseMargins_deg":[45,50,55],"jobs":3}
```

`sweep` 객체로 [스윕 설정](runs.md#상주-모드에서-ac-스윕-실행하기)의 주파수 범위(`from_Hz`, `to_Hz`), 점 수(`points`), 기준 피크(`peak`)를 바꿀 수 있습니다. 주입과 모드는 자동입니다. `step` 객체에는 [계단 설정](#계단-응답)의 `stimulus`, `channel`, `start_s`, `duration_s`, `tolerance`를 줄 수 있습니다. 예제의 바깥 전압 루프는 기본 부하가 2.5 → 1.25 Ω입니다. 원래 부하 계단과 맞추려면 `{"step":{"stimulus":{"id":"VR1","after":1.6666666666666667}}}`를 사용합니다.

스윕 범위와 계단 조건 등 요청에서 알 수 있는 오류는 조정 전 실행을 시작하기 전에 반환합니다. 스윕 끝은 기준 주파수의 절반 미만이어야 하고, 주파수 열을 자동 선택하려면 스윕 시작이 기준 주파수의 1/10 이하여야 합니다. 계단 직전에는 PI가 읽은 값을 확인할 수 있는 20주기가 필요합니다. `--check`에서 PI의 갱신 시계나 피드백 표본을 특정할 수 없으면 PI와 샘플러 이름, 사유를 확인하세요.

100 kHz PWM의 주기 시작에 PI가 갱신되면 200 kHz 샘플러가 그 주기의 시작과 중간에 읽은 값 중 시작 값을 씁니다. [지도 판정과 보관](runs.md#응답-지도-실행)에 따라 지표와 파형 열은 응답에서 읽습니다. 지도 실행은 기존 실행 10개를 밀어내지 않습니다.

**주변 확대**는 같은 파일과 PI에 첫 응답의 `sweepId`를 `sweep` 대신 넣고 두 축을 좁혀 다시 실행합니다. 예를 들어 4,500 Hz·50°의 양옆에 4,250 Hz·4,750 Hz와 47.5°·52.5°를 둡니다. 원본 리비전이 다르면 `revisionConflict`가 나옵니다. `--expect REV`로 실행 전에도 확인할 수 있습니다.

`rows`는 여유별로 주파수를 순서대로 나열합니다. `goal`은 입력값이며 `summary`는 전체 예상 교차 중 최소 위상 여유와 최소 이득 여유를 각각 선택합니다. 두 값이 서로 다른 교차에서 나올 수 있으므로 `gainCrossings`, `phaseCrossings`, `warnings`도 확인하세요. `status: "unavailable"`이면 `error.reason`에 측정 공백(`unmeasuredGoal`) 또는 음수 이득이 필요한 목표(`phaseMarginOutOfRange`) 등이 나옵니다. 결과가 있는 칸은 [판정과 파형](runs.md#응답-지도-실행)을 확인하고 `baseRevision`에 해당 칸의 `applyOps` 두 개와 정의 이름 `in`을 한 번에 적용합니다. 적용 뒤 다시 측정하세요.

### 벅 평균 사본

고정 주파수 벅에서 출력 전압과 인덕터 전류의 느린 변화를 반복해서 살펴볼 때 씁니다. 출력 경로에 파일이 있으면 실행 전에 `fileExists`로 거절합니다. 새 파일을 만들 때 원본과 사본을 종료 시각까지 모두 실행합니다. 대조를 통과해야 새 `.litzsim` 파일을 씁니다. 원본과 기존 파일은 덮어쓰지 않습니다.

```powershell
& {
    $result = Invoke-LitzSim average-buck examples/buck.litzsim mean.litzsim
    $result.comparison
    $result.warnings
    Invoke-LitzSim run mean.litzsim mean.litzwave
}
```

- 이상 직류 입력, 상단 NMOS 하나, 환류 다이오드, 직렬 L, 병렬 C와 저항 부하를 받습니다. 부하는 상수나 계단으로 구동하는 가변저항도 됩니다. `pwm` 고정 듀티 또는 `dutyPwm`과 느린 PI를 씁니다. 전압은 주기 시작, 전류는 켜짐 중앙에서 읽습니다. 예제는 `buck`, `buck-voltage-loop`, `buck-dual-loop`입니다.
- 비교기·캐리어, 디지털 PWM(다이오드형 포함), 동기 벅, 명시적 스위치 손실·데드타임, 전류 골 표본, 부스트, 중점 프로브, 공유 게이트, 비활성 소자와 서브회로를 통한 경로는 거절합니다. PI는 표본 나이퀴스트 주파수에서 근사 루프 이득이 1 이상이면 거절합니다. 이 검사로 안정성이 보장되지는 않습니다.
- 원본 기록 설정에 관계없이 처음부터 매 해석 행을 검사합니다. 전류가 0.1 mA를 넘지 않거나 넘은 뒤 다시 그 이하가 되면 거절합니다. 종료 직전의 출력 전압 시간 평균이 원본 대비 1%를 넘게 다르면 거절합니다. 평균 구간은 종료 시각에서 거꾸로 세어 마지막 1 ms와 실행 시간 안에 들어가는 최대 정수 주기입니다. 한 주기가 1 ms보다 길면 마지막 한 주기를 씁니다.
- 성공하면 `revision`, `diskRevision`과 함께 `comparison.endVoltageErrorPercent`에 종료 평균 전압 오차가 나옵니다. `voltage`와 `current` 각각에 종료 평균 쌍(`originalEndMean`, `copyEndMean`), 주기 평균의 최대 절대차 `maxDifference`(V, A), 해당 구간 `from_s`와 `to_s`, 이 절대차를 원본 종료 평균 절댓값으로 나눈 백분율 `percentOfOriginalEndMean`이 나옵니다.
- **경고는 완전한 PWM 주기의 최대 상대 오차 `maxPercent`로 판단합니다.** 각 주기의 절대차를 원본 종료 평균과 해당 주기 및 앞뒤 최대 50주기의 원본 시간 평균 중 절댓값이 작은 쪽으로 나눕니다. 주변 구간은 부하나 지령의 계단을 넘지 않습니다. 주기 도중 값이 바뀌면 그 주기는 따로 봅니다. 분모 `denominator`(V, A)는 해당 채널의 원본 주기 평균 절댓값 최댓값의 5% 이상입니다. 종료 시점에 남은 부분 주기는 최대 절대차 진단에만 포함합니다. 어느 채널이든 2%를 넘으면 `warnings`에 `buckTransientDifference` 한 건이 나옵니다.
- 기동 구간의 차이만으로도 경고가 날 수 있으며 위 세 예제 모두 기동에서 한 건씩 경고합니다. `comparison`의 전압·전류별 `maxPercent`와 발생 구간(`percentFrom_s`~`percentTo_s`)을 먼저 보고, 최대 절대차 `maxDifference`와 그 시각(`from_s`~`to_s`)도 확인하세요.
- 사본은 기존 신호 전원으로 중점 전압을 듀티 × 입력 전압, 입력 전류를 듀티 × 인덕터 전류로 만듭니다. 스위칭 리플은 사라지고 같은 초기 전류를 평균으로 읽습니다. 고정 PWM은 듀티 상수로 바뀌고 PI 회로의 PWM은 시계로 남습니다. 사라진 스위치의 기록과 고정 배선은 유지되지 않습니다. 해석 간격은 변환 당시 주기의 1/5이고 처음부터 매 행을 저장합니다. PWM 시계에 간격 경고가 나올 수 있습니다. 조건을 바꾸면 원본에서 다시 변환하세요. 리플·피크와 정밀한 과도 응답은 원본으로 확인합니다.

### PI 튜닝 사본

고정 주파수 PWM 회로에서 PI 하나를 지정하면 원본을 저장하지 않고 스윕과 계단 응답에 쓸 사본을 준비합니다. 서브회로 안에서는 `X1/PI`처럼 사용처 경로를 줍니다.

```powershell
& {
    Invoke-LitzSim tuning-map examples/buck-dual-loop.litzsim --block PI_I --check
    Invoke-LitzSim tuning-map examples/buck-dual-loop.litzsim --block PI_I --preview
    Invoke-LitzSim tuning-map examples/buck-dual-loop.litzsim --block PI_V --copies
}
```

- `--check`는 시뮬레이션 없이 `selection`에 루프 구분(`single`, `inner`, `outer`), 합산·센서·원래 지령, 표본 위치, 주입 ID와 재사용 여부, 원본의 Kp·Ki 편집 경로와 정의를 반환합니다. 센서 출력 바로 뒤, 첫 샘플러 앞에 주입합니다. 그 위치의 기존 주입은 재사용하며 다른 주입은 신호를 그대로 통과시킵니다. 스윕에는 `selection.injection` 하나만 지정하세요.
- `--preview`는 `loop`에 계단용 지령·부하와 출력 후보를 함께 줍니다. 바깥 PI를 고르면 안쪽 제어는 그대로입니다. 안쪽 PI를 고르면 원래 폐루프를 회로의 종료 시각까지 실행하고, 마지막 40개 PWM 주기 동안 제한기를 지난 지령의 시간 평균을 두 사본에서 상수로 씁니다. `operatingPoint`에 구간과 값, 이 구간에서 한계에 닿은 PI·제한기 ID(`saturated`)가 나옵니다. 예제는 6 ms의 부하 변경 이후 약 3.0001 A입니다.
- 안쪽 지령을 고정한 뒤에도 바깥 PI에서 PWM이나 다른 전력단 입력으로 신호가 전달되면 `--check`와 사본 준비 모두 `outerFeedback`으로 거절합니다. `targetId`에 표시된 바깥 PI의 다른 출력 가지를 확인하세요.
- 안쪽 동작점을 구할 때 가변저항·신호 전압원·신호 전류원의 계단이 종료 뒤에 예정돼 있으면 두 사본에서 측정 당시 값으로 유지합니다. `operatingPoint.held`에 고정한 계단 블록 ID와 값이 나옵니다. 예를 들어 기본 벅의 종료를 5 ms로 당기면 6 ms에 예정된 `LOAD` 변경을 적용하지 않고 2.5 Ω을 유지합니다. 안쪽 전압 루프에서 부하 계단을 시험할 때는 측정 당시 저항에서 시작하고 기본 변경 후 값은 그 절반입니다.
- 마지막 40주기 구간에 계단이나 시간 스위치 전환이 들어오면 양 끝 시각을 포함해 `unsettledCommand`로 중단합니다. 표본 시계가 있으면 실제 갱신 시각으로 판단합니다. 40주기가 확보되지 않거나 기동 램프와 겹쳐도 중단합니다. 지령 최댓값과 최솟값 차이가 평균 절댓값의 1%를 넘거나 어느 한 센서의 앞뒤 20주기 평균 차이가 뒤쪽 평균 절댓값의 1%를 넘으면 정착을 확인할 수 없습니다. `targetId`의 변경 뒤에 충분히 안정되도록 종료 시각을 늦추세요.
- 안쪽 사본의 부하·신호 전원은 상수와 계단을 지원하며 중간에 이득이나 AC 주입을 거칠 수 있습니다. 계단은 시계가 없거나 PWM 주기 시작 또는 위상 0°의 고정 시계로 갱신해야 합니다. 다른 변동 입력과 종료 이후의 시간 스위치 전환은 `varyingOperatingPoint`로 거절합니다.
- `--copies`는 `sweep`과 `step`에 두 회로 문서도 반환합니다. 각각 별도 파일에 저장하면 기존 `ac-sweep`과 `step-response`로 실행할 수 있습니다. 계단 응답의 합산 ID는 `loop.sum`입니다. 이 명령 자체는 격자 계산이나 계단 시험을 실행하지 않습니다.
- 가변 주파수, 교류 전원, 여러 PWM이나 공유 이득, 주입 경로를 하나로 정할 수 없는 경우에는 오류의 `targetId`와 `reason`을 확인하세요. 예를 들어 `sharedEdit`이면 이 PI만 쓰는 변수 또는 독립된 정의가 필요합니다.

### 보상기 조정

루프 이득을 한 번 측정한 뒤 `tuning-candidates`에서 보상기를 고르고 `tuning-preview`로 변경 결과를 **추정**합니다. 미리보기는 파일을 고치지 않습니다. [PI를 골라 실행한 스윕](#한-번-측정하고-응답-바꾸기)도 같은 명령을 씁니다. 처음에 전력단을 선택했거나 나중에 응답을 바꿔 봐도 조정에는 루프 이득을 씁니다. 개루프처럼 루프 이득 쌍이 없으면 `loopGainRequired`로 거절합니다.

다음은 [폐루프 벅](../../examples/buck-ac-sweep.litzsim) 사본의 예입니다. [빠른 시작](../../README.md#cli-빌드와-빠른-시작)의 `$cli`와 두 함수를 준비하고 저장소 루트에서 블록별로 실행하세요. `tuning-work`가 이미 있으면 복사 전에 멈춥니다. 다시 실습할 때는 새 폴더 이름을 쓰세요. 센서와 샘플러를 바로 연결한 회로에서는 `--inject INJ --loop` 대신 `--block PI`를 씁니다.

```powershell
. {
    $copy = New-LitzSimCopy examples/buck-ac-sweep.litzsim tuning-work buck-ac-sweep.litzsim
    $file = $copy.FullName
    $settings = '--inject INJ --loop --from-hz 50 --points 27 --peak 0.05 --jobs 2'.Split(' ')
    $sweep = Invoke-LitzSim ac-sweep $file @settings
    $base = @($file, '--sweep', $sweep.sweepId, '--expect', $sweep.baseRevision)
    Invoke-LitzSim tuning-candidates @base
    Invoke-LitzSim tuning-preview @base --block PI --frequency-hz 120
    $plan = Invoke-LitzSim tuning-preview @base --block PI --frequency-hz 120 --phase-margin-deg 94 --only 'summary,warnings,advisory,advisoryMessage,ops,in'
    $plan
}
```

- 후보의 `blockId`는 사용처를 포함한 경로이고 `instancePath`는 상위 블록 경로입니다. `before`와 `after`는 같은 루프의 바로 앞뒤 블록입니다. `source`는 원식, `block`은 평가한 값과 PI 주기, `targets`는 편집할 경로·정의·원식·값·사용처입니다. `measuredSource`, `measuredBlock`, `measuredTargets`는 측정 때 값입니다. 제외된 블록은 `excluded`의 `reason`과 `message`를 확인하세요.
- 고정 주파수 PWM의 켜짐 가운데(`onCenter`)나 꺼짐 가운데(`offCenter`)에서 전류를 읽는 PI도 조정할 수 있습니다. 이중 루프 벅에서 `ac-sweep`에 `--block PI_I`를 주면 실행 사본에서 바깥 전압 루프를 끊고 전류 지령을 고정합니다. 표본 위치는 그대로 둡니다. 조정할 때는 측정 당시의 고정값을 다시 쓰며, 편집안은 원본 회로에 적용합니다.
- 가운데 표본에서는 AC 주입부터 첫 샘플러까지 이득이나 필터를 거쳐도 됩니다. 각 블록에서 상수 블록(`constant`)이 직접 보낸 입력을 제외한 신호 경로가 하나여야 합니다. 기울기 보상 램프처럼 다른 신호가 합류하면 표본 시각에 따라 되먹임이 남아 `feedback`으로 제외됩니다.
- PI에 교차 주파수만 주면 Kp·Ki가 각각 0 이상일 때의 `phaseMarginRange_deg`를 받습니다. 위 조건에서 120 Hz는 약 85.61°~173.45°입니다. 75°는 음수 Kp가 필요해 거절하며 `error`에 같은 범위와 이유가 나옵니다. 경고점이나 실패 구간을 걸쳐 목표를 풀지 않습니다.
- 여유까지 주면 PI 두 값을 한 배치로 구합니다. 두 값을 같은 범위에서 독립적으로 편집할 수 있어야 합니다. 이득과 전체 배율이 따로 있는 전달함수에는 주파수만 줍니다. `K*Gc*Gf`의 독립적인 숫자 변수 K처럼 전체에 곱하는 값만 바꿉니다. `Gc*Gf`에 배율이 없으면 직접 값을 정하세요.
- 직접 입력은 목표 옵션 대신 `--ops ops.json`으로 보냅니다. 예를 들어 `[{"op":"setParameter","id":"PI","key":"kp","value":0.05}]` 또는 s-수식 벅의 `[{"op":"setVariable","name":"wc","value":"2*pi*5k"}]`입니다. 정의 안의 대상이면 `--in 정의명`을 붙입니다. 다른 소자의 실행값도 바뀌면 `error.relatedIds`를 확인하고 변경 후 다시 측정하세요.
- `--only`를 생략하면 예상 점과 모든 교차도 받습니다. `goalCrossing`은 목표를 포함한 구간의 교차 순번(1부터)입니다. `summary`는 전체에서 가장 작은 여유를 각각 고릅니다. 목표 위상 여유에서 최소 위상 여유를 뺀 값이 0.1°를 넘을 때만 `belowTargetPhaseMargin` 경고를 표시합니다. `lowGainMargin`은 음수를 포함해 이득 여유가 6 dB 미만일 때 표시되며 적용할 수 있습니다. 실측과 교차 수 차이가 달라졌는데 예상 위상 교차가 하나도 남지 않으면 `phaseCrossingCountChanged`로 경고합니다. 이때 이득 여유는 null이고 상태는 `none`입니다. `advisory`가 `sampledRipple`이면 표본 리플로 예상 오차가 커질 수 있습니다. `advisoryMessage`를 확인하세요. 이 안내는 `summary.warned`와 별개입니다.
- 대역 밖이나 측정 공백으로 목표를 계산할 수 없으면 `unmeasuredGoal`을 반환합니다. 계산된 루프 응답에 [0 dB 교차](#ac-스윕)가 없으면 `phaseMarginStatus`는 `none`입니다.

고정 위치를 매 PWM 주기에 한 번 읽는 단일 PI 루프의 [표본 리플 기록](runs.md#고정-위치의-표본-리플-기록)이 있으면 직접 입력(`--ops`)에만 보정을 적용합니다. `predictionMethod`가 `sampledFeedback`이면 측정 이득 M, 새 PI와 기존 PI의 응답 비 r에 대해 D = r + (1−r)Q를 계산하고 M r / D를 예상합니다. `responseRatio`는 기존 M r 방식입니다. 목표 계산, 옛 결과, PWM 켜짐·꺼짐 가운데 표본과 지원하지 않는 경로는 기존 방식을 사용합니다. `advisoryMessage`에서 두 방식의 차이를 확인하세요.

- D 크기가 0.20 미만이거나 1−r의 크기에 `windowDelta`를 곱하고 D 크기로 나눈 값이 0.03을 넘으면 보류합니다. 포화, 미정착, 약한 신호, 표본 주파수의 절반 이상, 측정 실패, 창 자료 누락도 보류합니다.
- `incompleteFeedback`과 `summary.incomplete`가 있으면 표시한 여유는 계산된 구간에서만 고른 값입니다. `rows[].error.code`를 확인하고 측정 범위와 주입 크기를 검토하세요.
- 계수 직접 입력에서 두 격자점 사이에 확인한 위상 교차가 있으면 그 단일톤도 예상에 씁니다. 세 점에서 이득과 위상이 단조롭게 변할 때 주파수에 대한 이차 보간으로 0 dB 교차를 추정합니다. 변경한 뒤에는 다시 측정하세요.

후보 응답의 `measuredWarning`은 직접 확인한 최소 이득 여유가 6 dB 미만일 때의 안내입니다. 확인 중에는 `summary`의 여유 상태를 함께 보세요. 계수를 바꾼 뒤의 `summary.basis`는 `estimated`입니다. 신뢰할 수 있는 추가 측정점도 예상에 사용합니다. 전체 예상 응답의 `draftTargets`는 입력 후의 원식과 계산값, `draftRevision`은 해당 편집을 반영한 문서 리비전입니다. `warningMessages`는 `warnings` 순서에 맞춘 안내 문장입니다.

예상과 경고를 검토한 뒤 반환된 `ops`와 `revision`으로 한 번에 적용하고 **같은 조건에서 재측정**합니다. 응답의 `in`이 정의 이름이면 적용할 때도 `--in 정의명`을 붙입니다.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $ops = ConvertTo-Json -InputObject $plan.ops -Depth 10
    $inputFile = New-Item -ItemType File -Path "$($copy.DirectoryName)/ops.json" -Value $ops
    $edited = Invoke-LitzSim apply $file --expect $plan.revision --ops $inputFile.FullName --only receipt
    $after = $edited.receipt.afterRevision
    $measured = Invoke-LitzSim ac-sweep $file @settings
    if ($measured.baseRevision -ne $after) { throw '측정한 회로가 편집 직후와 다릅니다.' }
    $measured.summary
}
```

위 예제의 120 Hz·94° 목표를 적용한 재측정은 119.99 Hz·94.02°, 이득 여유 3.95 dB였습니다. 적용 후 지난 측정에서 계속 조정하려면 `inspect`에서 새 `revision`을 읽어 `--expect`에 넣습니다. [저장한 측정과 상주 요청](runs.md#ac-스윕-요약)을 참고하세요.

### 해석 간격 안내

실행할 때 종료 시각을 적용 해석 간격으로 나눈 값이 2⁵³을 넘으면 스텝 번호를 정확히 표현할 수 없어 `timeStepLimitExceeded`로 거절합니다. 기록 시작을 늦추거나 기록 간격을 늘려도 해석은 0초부터 진행합니다. 해석 간격을 늘리거나 종료 시각을 줄이세요. 이 검사는 파일 열기와 편집에는 적용하지 않으며, 일괄 실행에서는 해당 조건만 실패합니다. 한도 안에서도 실행에 긴 시간이 걸릴 수 있습니다. 화면에서는 해석 스텝 수나 주기 사건 수 한도 오류에 수치가 빠져도 한국어로 한도와 조정 방법을 안내합니다. 적용 해석 간격과 종료 시각이 모두 유한하면 두 값을 표시하고, 예상 스텝 수는 유한할 때만 괄호 안에 표시합니다.

스위칭 파형을 비교할 때는 주기의 1/20 이하에서 시작하고, 스텝을 더 줄여 관심 지표가 수렴하는지 확인합니다. 500 kHz·듀티 25% 벅의 마지막 20주기에서 200 ns(주기의 1/10)일 때 PSIM 대비 인덕터 RMS·피크 한도를 넘었고, 100 ns(1/20)에서는 평균·RMS·피크 1%와 리플 5% 기준을 충족했습니다. [측정 조건과 판정](../spikes/2026-12-08-buck25-psim-step.md)

적용 해석 간격이 스위칭·공진·정현파 전원 주기에 비해 길면 실행 결과의 `warnings`에 `coarseTimeStep` 경고가 한 건 들어갑니다. 해석은 그대로 계속됩니다. 여러 기준에 걸리면 가장 짧은 권장 간격을 표시합니다.

| 근거 (`basis`) | 경고 조건 | 권장 간격 (`recommendedStep_s`) |
| --- | --- | --- |
| 스위칭 (`switching`) | 가장 짧은 스위칭 주기의 1/20 초과 | 해당 주기의 1/20 |
| 정현파 전원 (`source`) | 다이오드나 NMOS와 연결된 전원 중 가장 짧은 주기의 1/50 이상 | 해당 주기의 1/100 |
| 공진 (`resonance`) | 추정한 가장 짧은 LC 공진 주기의 1/20 초과 | 해당 주기의 1/40 |

`frequency_Hz`는 선택한 근거의 주파수입니다. `timeStep_s`는 [캐리어 상한](file-format.md#해석-설정)을 반영한 적용 간격입니다. 스위칭은 비교기로 이어지는 연속 입력 경로의 캐리어와 `pwm`·`dutyPwm`·`digitalPwm`의 주파수를 비교합니다. `phaseShiftPwm`은 설정 상한 `maxFrequency_Hz`를 씁니다. `partIds`에는 최고 주파수의 신호원이 모두 들어갑니다.

전원은 NMOS의 바디 다이오드도 고려합니다. 접지나 전압 측정, 제어 신호만 공유하는 전원은 제외하고 변압기로 연결된 전원은 포함합니다. `partIds`에는 이 중 가장 높은 주파수의 전원이 모두 들어갑니다. 실제로 다이오드가 켜지는지는 따지지 않습니다.

공진은 회로 연결과 변압비를 반영해 손실을 무시한 회로의 고유 주파수를 추정합니다. 공진 경로를 찾을 때 이상 전류계와 전류 센서의 양단은 같은 노드로 봅니다. `partIds`에는 선택한 모드에 참여하는 커패시터와 인덕터가 들어갑니다. [CLLC 기동 예](../spikes/2026-12-12-coarse-step-cllc.md)에서는 스위칭이 10 kHz여도 약 155.9 kHz 공진 때문에 1 µs에서 경고가 뜨고 약 160.36 ns를 권장합니다.

브리지의 다리가 전원에 연결되거나 자유로운 상태, 정류기의 차단과 대각선 도통 등 대표 상태만 살핍니다. 실제 도통 시간과 감쇠는 반영하지 않습니다. 회로를 조립할 수 없거나 L·C·이상 변압기 합계가 128개를 넘거나 서로 다른 다이오드 연결 또는 검토할 상태 조합이 256개를 넘으면 공진 계산을 생략합니다. 경고가 없어도 간격을 절반으로 줄여 관심 지표가 수렴하는지 확인하세요.

최상위 회로의 `inspect`와 `layout`은 `resolvedSimulation`에 계산한 요청 간격을 초 단위로 표시합니다. `inspect`의 `document.simulation`과 저장 파일에는 원문이 남습니다. 여러 `setSimulation`과 변수 편집은 마지막 상태에서 함께 검사합니다. 스윕에서는 점마다 간격을 다시 계산하고 잘못된 간격은 실행 전에 점 ID와 필드 경로로 알립니다. 간격에 영향을 주는 축에는 `commonUntil_s`를 쓸 수 없습니다.

두 간격 중 하나라도 수식이면 `batch`와 `batchStatus`의 각 유효한 행에 `resolvedSimulation.timeStep_s`가 표시되고 저장 간격도 수식이면 `resolvedSimulation.outputStep_s`가 표시됩니다. 단위는 초입니다. 해석 간격이 수식인 백그라운드 실행은 `status`의 `timeStepFormula`에 원문을, `integrationStep.requested_s`에 계산값을 남깁니다.

최상위 회로의 `inspect` 응답에는 같은 근거와 권장값, 경고 여부 `coarse`를 담은 `stepGuidance`가 들어갑니다. 스위칭·공진 주기를 구할 수 없고 전원 경고도 없으면 이 항목을 생략합니다. 공진은 권장 간격을 초과해도 주기의 1/20까지는 경고하지 않으므로 `coarse`를 확인하세요. `coarse`가 참이고 저장 간격을 유지할 수 있으면 `applyStep_s`에 적용할 값이 들어갑니다. PFC와 PFC 서브회로 예제는 500 ns마다 해석하고 1 µs마다 기록합니다. 사본에서 `timeStep_s`를 1 µs로 늘리면 권장 상한 800 ns를 넘습니다. 이때 `applyStep_s`는 기록 간격을 정수로 나눌 수 있는 500 ns를 제안합니다. 이 값으로 `setSimulation`의 `timeStep_s`를 바꿀 수 있습니다. 안내 자체는 회로에 저장하지 않습니다.

#### 짧은 펄스가 보이지 않을 때

입력에 인덕터를 직렬로 연결한 다이오드 브리지에서는 전류가 끊길 때 두 쌍이 아주 짧은 간격으로 번갈아 켜질 수 있습니다. 꺼지는 시각을 조금만 지나쳐도 인덕터 전류의 방향이 바뀌고, 그 전류가 차단 저항에 만든 전압이 반대쪽 다이오드를 켜기 때문입니다. 리츠심은 꺼지는 시각을 0.25 ps 이하까지 좁혀 이 반복을 줄입니다.

좁힌 시각에서도 반대쪽 두 다이오드가 곧바로 켜질 것으로 예상되면 한 번 더 좁힙니다. 더 이른 꺼짐을 확인하지 못하면 앞서 찾은 시각을 유지합니다. 이 보정은 전환을 검사하는 접합이 브리지의 다이오드 네 개뿐이고 두 교류 단자에 각각 외부 전류 경로가 하나씩 있으며, 적어도 한쪽 단자에 인덕터가 직접 연결된 회로에 적용합니다. 인덕터와 단자 사이에 직렬 전류계만 있어도 적용합니다. 그 사이에 저항이 있거나 입력에 분기가 있거나 변압기 2차가 교류 단자에 직접 닿으면 적용하지 않습니다.

다이오드가 다시 켜지는 시각은 결선과 관계없이 [순방향 전압이 허용폭에 들 때까지](#다이오드가-켜지는-시각) 좁힙니다. 반복이 사라져도 도통 중에 해석점이 없으면 전류 피크를 놓칩니다.

**한 해석 간격 안에서 다이오드가 켜졌다 꺼지거나 비교기 입력이 문턱을 두 번 넘으면 펄스 전체가 경고 없이 빠질 수 있습니다.** 반대로 켜져 있던 다이오드가 잠깐 꺼진 구간도 빠질 수 있습니다.

1. 예상하는 가장 짧은 도통 시간이나 펄스 폭 안에 여러 해석점이 들어가도록 `timeStep_s`를 정하세요. 예를 들어 폭이 5 µs라면 1 µs에서 시작합니다. 기록 간격만 줄여서는 해석에서 놓친 전환을 찾을 수 없습니다.
2. 회로와 제어, 초기조건을 그대로 두고 해석 간격을 여러 번 절반으로 줄이세요. `integrationStep.applied_s`가 실제로 줄었는지 확인하고, 같은 구간에서 전환 횟수와 시각, 전류 피크와 종료 전압을 함께 비교하세요. 전환과 피크를 비교할 때는 저장 간격(`outputStep_s`)을 생략해 매 해석점에서 기록하세요.
3. 두 번 같은 결과가 나와도 두 계산이 같은 펄스를 놓쳤을 수 있습니다. 예상한 전환이 모두 보이는지 먼저 확인하세요. 전환을 찾아도 피크나 종료 전압은 간격을 더 줄여야 수렴할 수 있습니다.

해석기는 구간 끝에서 다이오드와 NMOS 바디 다이오드의 도통·차단 조건을 확인합니다. 한 구간은 두 단계로 풀므로 앞 단계가 끝나는 시각에서도 확인합니다. 검사점 사이에 상태가 바뀌었다 돌아오면 전환 시각을 찾기 시작할 단서가 없습니다.

정현파 전원은 위상으로 마루와 골의 시각을 계산해 다이오드 전환을 추가로 검사합니다. 검사만으로 제어를 갱신하거나 파형에 행을 추가하지 않습니다. 10 V 피크·1 kHz 반파 정류기에서는 1 ms 간격으로도 도통과 소호를 찾습니다. 주파수만 10 kHz로 바꾸면 같은 간격에서 열 쌍을 찾습니다. 소호 시각과 충전 전압은 여전히 해석 간격에 민감합니다.

같은 주파수의 정현파 전압원을 두 개 이상 직접 직렬로 이으면 연결 방향에 따라 더하거나 뺀 전압의 마루와 골도 검사합니다. 각 전원의 내부 저항이 0이고 중간 마디에 접지나 전류가 흐르는 다른 가지가 없어야 합니다. 중간 마디에 전압계, 노드 전압계(프로브), 전압 센서를 연결해도 검사합니다. 예를 들어 1 V 피크·1 kHz인 0°와 90° 전원을 더하면 합의 마루는 125 µs입니다. 이때 도통을 찾아도 그 시각에 기록한 표본이 없으면 파형에서 전류 피크를 볼 수 없습니다.

Y결선처럼 전원 사이의 마디가 접지되거나 여러 갈래로 나뉘어도, 두 상 사이에 다이오드를 직접 연결하거나 고정 저항·전류계와 직렬로 연결하면 선간 전압의 마루와 골을 검사합니다. 이때도 전원들의 주파수가 같고 내부 저항이 0이어야 합니다. 다이오드와 직렬 저항·전류계 사이에는 다른 전류 경로가 없어야 합니다. 예를 들어 1 V 피크·1 kHz인 0°와 −120° 두 상의 전압 차는 약 166.667 µs에 최대가 됩니다. 이 두 상 사이에 Vf 1.732 V 다이오드와 1 Ω을 직렬로 연결하면 19 µs 간격에서도 약 165.45 µs에 켜지고 167.89 µs에 꺼지는 전환을 찾습니다. 전류 피크를 확인할 때는 도통 구간 안쪽이 기록되도록 간격을 더 줄이세요.

부하 전류가 여러 갈래로 나뉘어도 다이오드가 속한 전기 묶음에 커패시터와 인덕터가 없으면 접합별로 마루와 골을 검사합니다. 차단 중에는 양단 전압을, 도통 중에는 전류를 봅니다. 이 검사는 회로에 정현파 전원이 두 개 이상 있고 주파수가 모두 같으며 신호 입력 전압원·전류원이 없을 때 적용합니다. 예를 들어 1 V 피크·1 kHz인 3상 전원을 6다이오드 브리지(Vf 0.866 V)에 연결하고 출력에 1 Ω을 바로 물리면 19 µs 간격에서 한 주기에 전환 12회를 찾습니다. 두 상 사이에 게이트를 끈 NMOS(바디 다이오드 Vf 1.732 V)와 1 Ω을 직렬로 연결한 경우에는 같은 간격에서 전환 2회를 찾습니다.

직류 자체에는 마루·골이 없습니다. 전원 사이에 전류계·전류 센서·직류 전압원 등 다른 소자가 끼면 전원끼리 직접 합쳐 검사하지 않습니다. 주파수가 서로 다르거나 커패시터·인덕터의 응답으로 다이오드 양단 전압의 마루가 이동하면 짧은 펄스를 경고 없이 놓칠 수 있습니다. 해석 간격을 줄여 전환 횟수와 시각을 비교하세요.

계산량을 제한하기 위해 적용 해석 간격 하나에 32주기를 초과하는 전원은 마루·골 검사를 생략합니다. 전기 회로에만 쓰는 사인 전원은 이 때문에 실행이 거절되지는 않습니다.

325 V 피크·50 Hz 반파 정류기(100 Ω과 470 µF 병렬, 초기 0 V)를 한 주기(20 ms) 간격으로 풀면 5.215 ms에 일어날 소호를 6.916 ms에 찾고, 20 ms의 전압은 236.7 V 대신 206.4 V가 됩니다. 이때는 200 µs 이하로 줄이세요. 다이오드 양단 전압이 문턱을 살짝 넘는 짧은 도통은 권장 간격에서도 놓칠 수 있습니다.

정류 회로 7종에서 권장 간격으로 계산한 값과 주기의 1/20,000 간격으로 계산한 값의 차이가 전압 평균은 최대 약 0.4%, 전압 리플과 다이오드 전류 피크는 약 5%, 전류 RMS는 약 11%였으므로, RMS처럼 파형 모양에 민감한 값은 간격을 더 줄여 수렴하는지 확인하세요.

비교기는 삼각파의 마루·골, 톱니파의 리셋, 램프의 꺾임에서 구간을 나눕니다. 게이트로 이어지는 연속 캐리어는 한 주기를 최소 열 번 나눠 해석합니다.

전기 센서가 없는 연속 신호 중 다음 경우에는 두 입력의 차가 구간 안에서 가장 커지거나 작아지는 시각도 확인합니다. 양 끝에서 출력이 같아도 중간에 문턱을 넘었다가 돌아오면 첫 전환부터 찾습니다. 여기서 직선은 램프와 상수에 합·차와 이득을 적용한 신호의 한 구간입니다.

- 두 직선의 곱을 직선 문턱과 비교할 때
- 직선 각도의 sin·cos 또는 두 성분이 고정된 Park·역 Park 변환 출력을 일정한 문턱과 비교할 때
- atan2(y, x)에서 x가 양의 상수이고 y가 직선일 때 직선 문턱과 비교하는 경우
- 삼각파와 상수에 사인파를 더하거나 뺀 문턱을 비교할 때. 사인파는 직선 각도를 sin에 넣어 만들고 진폭은 이득 블록 하나로 조절할 수 있습니다. 삼각파의 한 직선 구간에서 여러 주기가 지나도 차이의 마루와 골을 시간순으로 최대 4,096쌍까지 확인합니다. 그 뒤에는 구간 끝만 확인하므로 더 늦게 생기는 짧은 펄스는 놓칠 수 있습니다.

내부 저항이 0인 정현파 전원의 두 단자에 전압 센서를 바로 연결하고 그 출력을 상수와 비교하면, 전압의 마루와 골 사이에 생기는 짧은 펄스도 찾습니다. 센서 단자 방향과 이득의 부호를 반영합니다. 예를 들어 1 kHz, 위상 40.5°, 피크 1 V의 전압을 이득 1로 읽어 cos(0.01π)와 비교하면 25 µs 간격에서도 132.5~142.5 µs의 펄스를 찾습니다. 센서와 비교기 사이에 샘플러를 넣으면 비교기는 표본 사이에 유지된 센서 값을 씁니다.

극값에서 전환이 없으면 그 시각에 제어 상태를 갱신하지 않습니다. 다음 해석점에는 해당 해석점 시각의 제어 값이 기록됩니다.

위 신호를 비교기에 직접 연결하세요. 위의 삼각파와 문턱 조합을 제외하면 곱이나 sin 뒤에 이득이나 합 블록을 거칠 때 극값을 검사하지 않습니다. 센서 되먹임, LC 공진, 적분기나 필터·전달함수 출력, 여러 비선형 연산이 섞인 경우에는 짧은 펄스가 경고 없이 빠질 수 있습니다. 해석 간격을 줄여 전환 횟수와 시각, 듀티를 함께 비교하세요.

`coarseTimeStep`은 주기와 해석 간격을 비교합니다. `inrushTimeStep`은 커패시터 충전 전류나 인덕터 입력 회로의 기동 피크가 간격에 민감할 때, `comparatorChatter`는 한 비교기에서 적용 간격 하나에 전환을 5,000번 이상 기록했을 때 알립니다. 세 경고 모두 빠진 전환을 찾아내지는 않습니다.

다음은 마루·골 검사와 독립 신호 비교기 개선 전에 측정한 [같은 회로에서 간격만 바꾼 사례](../spikes/2026-12-26-double-crossing.md#손계산과-현재-빌드-재현)입니다.

| 회로 | 긴 간격에서 놓친 전환 | 짧은 간격에서 확인한 결과 |
| --- | --- | --- |
| 10 V 피크·1 kHz 반파 정류기 | 1 ms 간격에서 충전 펄스가 빠져 종료 전압이 0.89 V였습니다. 경고는 없었습니다. | 1 µs 간격에서 약 31~275 µs에 도통했고 종료 전압은 4.78 V였습니다. |
| 램프 신호 x로 계산한 x(1−x)를 0.2475와 비교하는 게이트 회로 | 10 µs 간격에서 폭 5 µs의 펄스가 빠져 피크 전류가 약 1 µA였습니다. 경고는 없었습니다. | 1 µs 간격에서 22.5 µs에 켜지고 27.5 µs에 꺼졌으며 피크는 약 1 A였습니다. |
| 48 V 직류 부스트 회로 | 50 µs 한 스텝에서 다이오드가 꺼졌다 다시 켜지는 두 전환이 빠졌습니다. LC 공진 경고만 나왔고 종료 전압은 47.95 V였습니다. | 10 ns 간격에서 약 0.807 µs에 꺼지고 4.993 µs에 다시 켜졌습니다. 종료 전압은 49.04 V로 약 1.10 V 높았습니다. |

### 파형 기록

CLI의 `wave`는 각 점의 `row`, `t_s`, `value`를 JSON으로 출력합니다. 플러그인 화면과 Host 사이에서만 `pointFormat: "f64le"`로 점 배열을 Base64로 묶습니다. 기본 형식은 점마다 행 번호·시각·값 순으로 리틀 엔디언 f64 세 개(24바이트)입니다. 화면이 `compactRows: true`도 보내면, 첫 행부터 모든 행의 상대 번호가 0~65535 안에 드는 채널은 `rowBase`에 첫 행 번호를 담고 각 점의 행 번호만 리틀 엔디언 u16 상대값으로 보냅니다(점당 18바이트). 화면은 `rowBase`가 있는 채널만 상대값에 첫 행 번호를 더합니다. 빈 배열은 그대로 둡니다. 이 옵션은 상주 코어로 전달하지 않습니다.

`wave`의 조회 범위, `measure`의 통계 구간, `batch`의 측정 범위 검사에는 해석기와 같은 시각 판정을 씁니다. `wave`는 `--from`과 `--to`에 해당하는 표본을 양쪽 모두 포함합니다. 두 시각의 차이가 큰 쪽 시각의 8 × 기계 엡실론(f64) 이내이면 같은 시각으로 봅니다. 전환점에서 시작하는 구간은 오른쪽 값부터, 전환점에서 끝나는 구간은 왼쪽 값까지 계산합니다. 폭이 0인 구간은 왼쪽 값을 씁니다.

결과 파일에서 같은 시각의 두 행은 왼쪽 값과 오른쪽 값 순으로 기록합니다. 왼쪽은 그 시각의 사건이 일어나기 직전, 오른쪽은 모두 일어난 뒤입니다. 스위치·다이오드가 전환되거나 기록하는 신호 가운데 하나라도 두 값이 다르면 두 행을, 그 밖에는 한 행을 남깁니다. 한 시각에 세 행 이상은 두지 않습니다. 시각 0에는 오른쪽 값만 있습니다.

같은 시각에 [전류가 1,000배 넘게 뛴 기록](#전류-급증-경고)이 있으면 실행이 끝난 뒤 `warnings`에 `currentJump`가 표시됩니다.

각 행의 신호는 모두 그 시각, 그 쪽의 값입니다. 센서는 같은 행의 전압·전류를, 합산·이득·수식 블록은 같은 행의 입력을 계산한 값입니다. 램프나 캐리어처럼 이어지는 신호는 두 행에서 같습니다. 다음 경우는 그대로 읽으면 다르게 이해할 수 있습니다.

- 시계 없는 PI·적분기·전달함수는 입력이 해석 구간의 경계에서 계단으로 바뀌면 바뀌기 직전 입력으로 지난 구간의 적분을 마칩니다. 오른쪽 행에는 새 입력에 따른 PI의 비례항과 전달함수의 직접 전달이 즉시 반영됩니다. 예를 들어 출력 제한에 걸리지 않는 PI에서 Kp가 8이고 입력이 0에서 2로 뛰면 두 행의 출력 차이는 16입니다. 해석 간격을 절반으로 줄여도 같은 경계에서 차이는 16입니다.
- 입력이 구간 안에서 바뀌고 구간이 나뉘지 않으면 다음 경계에서 새 입력이 지난 구간의 적분에 들어갈 수 있습니다. 시계가 있는 PI·적분기는 첫 틱부터 새 입력과 명목 주기를 씁니다. [샘플링과 갱신 시점](control.md#샘플링과-갱신-시점)을 참고하세요.
- PI가 한계에 걸려 그 구간의 적분을 버린 시각에는 오른쪽 값이 실제로 내보낸 출력입니다. 버린 적분은 다음 계산에 쓰이지 않습니다.
- 제어 계산이 없는 시각(다이오드가 스스로 꺼지는 시각 등)에는 마지막 상태에서 그 시각까지 계산해 본 값을 적습니다. 제어 상태는 바꾸지 않습니다. 직전 계산에서 한계에 걸려 적분을 버린 PI와, 직전 계산 뒤에 입력이 계단으로 바뀐 PI·적분기·전달함수는 이어서 계산할 상태가 없어 아래 신호처럼 이전 방식의 값을 적습니다.
- 뛰는 시각을 해석기가 따로 찾지 않는 신호는 이전 방식의 값을 유지합니다. 왼쪽 행에 바로 앞 계산의 값이 들어갈 수 있어, 두 행의 차이가 실제 계단이 아닐 수 있습니다. 다음 신호와 이 신호를 받는 블록이 해당합니다. 샘플러나 비교기를 거친 뒤의 신호는 해당하지 않습니다. 정확한 목록은 실행마다 [`recording.keptChannels`](runs.md#실행-기록)에 나옵니다.
  - 연속으로 변하는 입력을 받는 `atan2`, NOT, 논리 블록과, 그런 입력으로 나누는 곱셈·나눗셈 블록
  - 연속으로 변하는 값에 `sign`, `floor`, `ceil`, `tan`, `atan2`를 쓰거나, 그런 값으로 나누거나, 지수가 양의 상수가 아닌 거듭제곱을 쓰는 수식 블록
  - 음의 주파수로 도는 사인 전원의 위상각, 되먹임 고리 안의 되감는 적분기
  - 계산하는 시각과 시각 사이에서 뛴 되감는 적분기, 사인 전원의 위상각, 계단, 톱니파 캐리어. 뛴 직후의 저장 시각에서만 그렇습니다. 이 신호를 적분한 PI·적분기·전달함수는 실행이 끝날 때까지 그렇습니다.

`outputStep_s`를 지정하면 저장 격자 밖의 전환은 적분에 반영되고, 저장 격자는 시각 0을 기준으로 합니다. `outputStart_s`로 기록을 늦추면 기존 격자나 적분 결과에서 그 시각 이상의 행만 남깁니다. 반올림 차이가 해석기의 같은 시각 판정 범위 안이면 시작점의 행도 포함합니다. 시작 시각이 두 저장 시각 사이에 있으면 다음 저장 시각부터 기록합니다. 종료점은 항상 포함합니다. 예를 들어 종료 시각이 140 ms인 PFC 회로에서 `[{"op":"setSimulation","key":"outputStart_s","value":0.12}]`를 적용하면 마지막 20 ms의 파형을 저장합니다.

전환 시각의 오른쪽 행을 구할 때는 커패시터 전압과 인덕터 전류를 고정하고 먼저 폭 0으로 풉니다. 커패시터와 전압원만으로 닫힌 고리나 인덕터끼리만 만나는 마디 때문에 이 계산이 불가능하면, 저장 소자에 해석 간격의 1만분의 1을 탐침 폭으로 씁니다. 해석 간격이 40 ns이면 탐침 폭은 4 ps입니다. 전원을 읽는 시각과 행에 적는 시각은 전환 시각 그대로입니다. 탐침 계산은 다음 구간에서 쓸 커패시터 전압과 인덕터 전류를 바꾸지 않습니다. [사인 전압원의 오른쪽 전류 예시](#전환-시각의-오른쪽-행)를 참고하세요.

브리지 다리의 두 스위치에 병렬 커패시터를 두고 그 다리를 DC 링크 커패시터나 직류 전압원에 연결하면 이런 고리가 생깁니다. 스위치나 다이오드가 켜질 때 병렬 커패시터에 전압이 남아 있다면, 탐침 계산에서는 남은 전하가 이 짧은 시간에 모두 옮겨 간 것으로 봅니다. 그래서 고리에 있는 스위치·다이오드·커패시터의 전류가 켜지는 시각의 오른쪽 행에 크게 기록됩니다. 크기는 대략 `커패시턴스 × 남은 전압 ÷ (해석 간격 ÷ 10000)`입니다. 2 nF에 1 mV가 남으면 40 ns에서 0.5 A입니다. 커패시턴스는 고리에서 함께 충전·방전되는 커패시터의 합이므로, 두 스위치에 1 nF씩 두면 2 nF입니다. 전류는 `남은 전압 ÷ 도통 저항`을 넘지 않으므로 도통 저항이 크면 이 식보다 작습니다. 스위치와 다이오드에 1 nF씩 둔 부스트에서 96 V가 남은 채 40 ns 간격으로 켜면 식의 값은 약 48,000 A이고, 기록되는 전류는 도통 저항 10 µΩ에서 47,954 A, 1 mΩ에서 32,129 A, 50 mΩ에서 1,852 A입니다. 이때 큰 전류는 그 행에 기록되는 값일 뿐이며, 이어지는 해석은 켜지기 직전의 커패시터 전압과 인덕터 전류에서 계속합니다.

- 바디 다이오드 순방향 전압을 적지 않은 NMOS가 전압이 거의 남지 않은 채로 켜지는 영전압 전환에서는 이 값이 작습니다. 순방향 전압을 적지 않은 [OBC 스위칭 예제](../../examples/obc-switch.litzsim)를 40 ns 간격으로 180 ms 해석해 모든 전환을 기록했을 때, 바디 다이오드가 켜지는 오른쪽 행의 다이오드 전류는 같은 행의 공진 전류보다 최대 6.5% 컸습니다.
- NMOS에 [바디 다이오드 순방향 전압](file-format.md#mosfet과-다이오드)을 적고 병렬 커패시터를 두면 영전압 전환에서도 이 값이 큽니다. 바디 다이오드가 도통하는 동안 켜지므로 켜질 때마다 커패시터에 순방향 전압이 남기 때문입니다. 같은 OBC 예제에서 저장 간격(`outputStep_s`)을 빼고 NMOS 8개에 0.7 V를 적어 0.4 ms까지 해석하면, 스위치 전류 `X2/Dah_A`의 크기는 최대 21.0 A에서 357.6 A로, 0.2 ms부터 0.4 ms까지의 RMS는 8.56 A에서 12.08 A로 커집니다. 직렬 인덕터 전류 `X2/I1_A`의 RMS는 두 경우 모두 12.09 A입니다.
- 전압이 남은 커패시터를 스위치가 닫는 하드 스위칭에서는 수만 A가 넘는 값이 기록될 수 있습니다. 이 값은 소자에 실제로 흐르는 전류가 아닙니다. 다음 행까지 직선으로 이어지므로 그 채널의 평균과 RMS에도 섞입니다.
- 고리 없이 스위치에 병렬 커패시터만 있는 회로에서는 오른쪽 행의 전류가 `남은 전압 ÷ 도통 저항`입니다. 도통 저항이 기본값 10 µΩ이면 95 V에서 약 950만 A입니다. 다이오드가 도통하는 동안 스위치가 켜지면 곧이어 다이오드가 꺼지고, 그 시각의 두 행에도 큰 전류가 기록됩니다. 96 V가 남은 1 nF를 40 ns 간격으로 해석한 부스트에서는 961만 A가 기록되고 0.1 ps 뒤의 두 행에 484만 A가 기록됩니다.
- 전류의 최댓값·최솟값이 예상보다 크면 그 시각부터 해석 간격 두 개 뒤까지의 행을 확인하세요. 켜지는 시각의 둘째 행에서 갑자기 커졌다가 그 안에 인덕터 전류 수준으로 돌아오면 이 값입니다. 해석 간격보다 훨씬 짧은 시간 뒤에 붙은 큰 행도 함께 봅니다. 켜진 직후 다이오드나 바디 다이오드가 꺼지면서 생긴 행입니다. 대개 한 간격 뒤의 행에서 돌아옵니다.
- `outputStep_s`로 저장 간격을 두어도 이 값은 없어지지 않습니다. 저장 격자 밖의 전환 행은 저장하지 않지만, 전환 시각이 저장 격자와 겹치면 두 행을 모두 저장합니다. 100 kHz PWM을 1 µs마다 저장하면 모든 켜짐이 겹칩니다. 이때는 큰 값에서 다음 행까지의 직선이 저장 간격만큼 길어져 평균과 RMS가 더 크게 틀어집니다. 저장 간격이 해석 간격의 두 배 이상이면 켜진 직후의 행은 저장되지 않고 다음 저장 행에서 인덕터 전류 수준으로 돌아와 있습니다.
- 이런 회로에서는 그 스위치·다이오드·커패시터 전류의 최댓값·최솟값·평균·RMS 대신 직렬 인덕터의 전류를 보세요. 전류계로 재려면 두 스위치와 병렬 커패시터를 모두 묶은 바깥쪽에, 인덕터와 직렬로 두세요. 스위치와 병렬 커패시터 사이에 두면 스위치와 같은 큰 값이 기록됩니다. 스위치 하나와 그 커패시터만 묶은 바깥쪽에 두어도 맞은편 커패시터나 다이오드의 전류가 지나갑니다. 위에서 1 nF를 두 개 둔 부스트를 40 ns 간격으로 해석하면, 전류계의 최댓값은 스위치와 커패시터 사이에서 47,954 A, 스위치 하나와 그 커패시터의 바깥쪽에서 23,978 A, 인덕터와 직렬인 자리에서 5.8 A입니다.

Windows에서는 실행 완료 JSON의 `solverThreadCycles`에 솔버 스레드의 사이클 차이를 기록합니다. 회로 읽기와 결과 파일 쓰기는 측정 구간 밖입니다.

[해석 설정의 필드와 기본값](file-format.md#해석-설정)을 참고합니다.

#### 전류 급증 경고

같은 시각의 두 행에서 `|오른쪽 전류| > 1,000 × max(1 A, |왼쪽 전류|)`이면 `currentJump`로 알립니다. 예를 들어 왼쪽이 −0.2 A라면 오른쪽 크기가 1,000 A를 **넘을 때만** 해당합니다. 전환 직후의 큰 값에서 다음 기록까지 직선으로 이으면 그 행이 평균과 RMS를 크게 바꿀 수 있습니다. 이 경고만으로 실제 소자의 과전류나 손실을 판정할 수 없습니다.

- `run`과 완료한 실행의 `warnings`에는 소자별로 한 건만 남습니다. `partIds`는 전류를 기록한 소자의 경로입니다. 전류계 채널이면 전류계를 가리킵니다.
- `currentJump.count`는 횟수입니다. `first`는 처음 기준을 넘은 기록이고 `peak`는 그중 오른쪽 전류의 절댓값이 가장 큰 기록입니다. 같은 크기라면 먼저 나온 기록을 씁니다. 두 기록에 시각 `time_s`와 부호를 유지한 `left_A`·`right_A`가 들어갑니다. 다음 행이 있으면 그때까지의 간격 `nextInterval_s`도 들어갑니다.
- **저장한 전류와 행만** 비교합니다. 시각 0의 한 행, 기록하지 않은 소자, 기록 시작 전이나 저장 격자 밖에서 빠진 전환은 알 수 없습니다. 의심되는 소자의 전류 기록을 켜고 저장 간격을 비운 뒤 전환 전후를 비교하세요.

### 측정 기준과 회로 진단

노드 전압계의 단자 `p`는 연결한 네트의 전기·신호 영역을 따릅니다. 전기 네트에서는 전류를 흘리지 않고 `p`의 전압에서 접지 전압을 뺀 값을 `VP1_V` 같은 채널에 기록합니다. 이때 접지 소자가 없으면 실행 요청을 거절하고 노드 전압계 ID를 알립니다.

Litzio 화면의 **측정 → 노드 전압계** 또는 `N`으로 배치한 뒤, 단자 `p`를 측정할 네트의 단자에 연결합니다. 실행 후 **파형 화면 → 그래프 추가 → 신호 추가**에서 전기 네트의 `VP1_V (V)` 또는 신호 네트의 `VP1 (1)`을 선택할 수 있습니다. 두 단자 전압계와 전류계는 전기 네트에 연결합니다.

[전원과 전기 소자 규격](file-format.md#전원과-전기-소자)을 참고합니다.

### 다이오드가 켜지는 시각

다이오드와 MOSFET의 몸체 다이오드가 켜질 때, 전환 직전의 순방향 전압이 문턱을 얼마나 지났는지 확인합니다. 초과량이 크면 같은 저장 상태에서 시각을 좁혀 다시 풉니다. 저장 간격을 바꾸지 않아도 전환 시각과 이후의 파형이 달라질 수 있습니다.

구간 시작 때 순방향으로 이어진 두 접합의 양 끝 전압 차이(절댓값)에 두 접합의 순방향 전압 설정값(Vf)을 더하고 1,600으로 나눕니다. 경로가 여러 개면 가장 작은 값을 씁니다. 짝이 없으면 해당 접합 전압의 절댓값에 그 접합의 Vf를 더하고 1,600으로 나눕니다. 기본 허용폭은 최소 1 µV, 최대 0.25 V입니다. 출력이 0 V에 가까워도 각 Vf가 0.7 V인 브리지에서는 약 0.875 mV입니다.

전환 전후의 두 후보 시각 사이에 컴퓨터가 표현할 수 있는 시각이 더 없을 때가 있습니다. 같은 저장 상태에서 전진해 문턱 양쪽임을 확인한 경우에만 그 한 눈금 동안의 접합 전압 차이까지 허용합니다. 이때도 0.25 V를 넘길 수 없습니다. 이 허용폭은 전환 탐색에만 적용됩니다.

먼저 최대 32회 다시 풉니다. 그래도 초과가 남으면 후보 구간을 최대 53회 더 절반으로 나눕니다. 어느 단계든 초과량이 허용폭 안에 들면 바로 멈추고, 컴퓨터가 표현할 수 있는 이웃한 두 시각에 이르러도 멈춥니다. 다이오드의 연결 방식과 관계없이 모든 접합에 적용합니다. 인덕터 전류가 끊긴 직후처럼 전압이 수 ps 안에 뒤집히는 회로에서 필요합니다.

여기까지 좁혀도 초과가 남거나, 오른쪽 재검사로 옮긴 시각에서 기본 허용폭을 넘으면 `forwardRootResidual`로 중단합니다. 오류에 표시된 소자의 Vf와 단위, 직렬 인덕턴스와 전원 설정을 확인하세요. 해석 간격을 줄여도 같은 시각에서 표현할 수 있는 시간 눈금은 바뀌지 않습니다.

### 시작 시각의 전압과 전류

직류·사인 전압원과 커패시터가 직렬 저항 없이 닫힌 경로를 이루고 초기 전압이 서로 맞으면, 전압이 변하는 속도로 첫 전류를 구합니다. 경로에 전류계나 전류 센서가 있어도 같습니다. 예를 들어 0 V에서 상승하는 10 V(첨두값)·1 kHz 사인 전압원에 1 µF를 바로 연결하면 첫 전류는 `C × dV/dt = 1 µF × 2π × 1 kHz × 10 V ≈ 62.832 mA`입니다. 시각 0에 센서가 읽는 전기 해와 제어 신호를 적용한 뒤 기록하는 전기 해에 같은 규칙을 씁니다. 첫 표본으로 게이트를 정하면 두 해의 스위치 상태는 다를 수 있습니다.

벅 변환기에서 스위치와 다이오드가 모두 꺼져 있어도 각 소자에는 10 MΩ의 누설 저항이 있습니다. 입력이 5 V이고 인덕터 초기 전류가 0 A이면 두 저항이 전압을 반씩 나눠 스위칭 마디는 2.5 V로 시작합니다. 출력 초기 전압이 0 V라면 아주 짧은 과도 뒤에 이 마디도 0 V에 가까워집니다. 인덕터가 100 µH일 때 시정수는 `L / (R ∥ R) = 20 ps`입니다. 해석 간격이 1 µs이면 첫 행과 다음 행 사이의 이 빠른 변화를 구분할 수 없습니다.

`litzsim parts dcCurrent`로 [직류 전류원](file-format.md#직류-전류원)의 단자와 단위를 조회합니다. `{"op":"setParameter","id":"I1","key":"current_A","value":2}`로 전류를 바꿉니다. I1.n을 10 Ω 저항의 p에, I1.p를 저항의 n에 연결하면 저항 전압은 20 V, I1_V는 −20 V입니다.

5 V 직류 전압원에 초기 전압 0 V인 커패시터를 바로 연결하면 두 전압 조건을 동시에 만족할 수 없습니다. 해석은 시작하지만 첫 전류는 해석 간격에 따라 달라지므로 실제 돌입 전류의 피크를 예측하는 데 쓰지 마세요.

전원과 커패시터 사이에 직렬 저항이나 닫힌 스위치가 있으면 양쪽 초기 전압이 같을 때 그 저항을 지나는 첫 전류는 0 A입니다.

돌입 전류 시험에서는 실제 커패시터 ESR과 전원 내부 저항을 입력하고 커패시터와 직렬로 전류계를 넣습니다. 충전 시정수(경로의 직렬 저항 합 × 용량)보다 작은 `timeStep_s`를 지정하고, 스텝을 줄여 피크가 수렴하는지 확인합니다. 전원과 커패시터가 직결되거나 분기 없는 저항·전류계로 이어진 경로에서 시정수가 스텝의 1/10보다 짧으면 `inrushTimeStep` 경고를 냅니다. 경고의 `partIds`, `timeConstant_s`, `timeStep_s`는 관련 소자와 시간(초)을 나타냅니다. 이때 돌입 전류 피크가 time-step에 좌우되며 해석은 계속합니다.

인덕터 전류를 고정했을 때 접합이 있는 회로가 두 전압망 이상으로 나뉘면, 두 인덕터를 거쳐 닫히는 경로의 기동 피크에도 `inrushTimeStep`을 사용합니다. 각 전압망에서 다이오드 방향을 따라 소자 수가 가장 적은 경로를 하나씩 찾습니다. 두 경로를 이은 고리에 직류 또는 정현파 전원, 고정 저항, 다이오드가 있어야 합니다. 커패시터가 고리의 서로 다른 두 마디를 직접 잇고 양단 전압이 이상 전압원으로 고정되지 않을 때만 그 고리를 제외합니다. 접지만 공유하는 보조 회로는 이 경고에 영향을 주지 않습니다. `partIds`는 도통할 수 있는 경로의 소자입니다. 실제로 켜진 소자는 파형에서 확인하세요. `timeConstant_s`는 경로의 인덕턴스 합을 도통 저항과 내부 저항을 포함한 저항 합으로 나눈 값입니다.

적용 간격을 이 시정수로 나눈 값을 x라고 하면, 첫 칸의 후진 오일러 두 반 스텝과 다음 칸의 TR-BDF2로 계산한 RL 계단 응답의 초과율은 `((√2−1)x−1) / ((1+x/2)² (1+(1−1/√2)x)²)`입니다. 이 값이 1%를 넘으면 가장 큰 초과율을 보인 경로 한 건을 알립니다. 실제 회로의 피크 오차를 보장하는 식은 아닙니다. 예를 들어 시정수가 0.2 µs이고 간격이 1 µs이면 이론상 약 1.44% 높게 나옵니다. 해석은 그대로 계속되므로 간격을 줄여 부하 전압과 전류 피크가 수렴하는지 확인합니다.

저항 없이 이상 전압원만으로 닫힌 루프는 `singularCircuit`으로 거절합니다. `targetId`에 관련 소자 하나를, `message`에 실패 시각과 관련 소자 ID를 표시하고, 직렬 저항을 넣으라는 안내를 함께 냅니다.

[파형 파일 규격](file-format.md#파형-파일)을 참고합니다.

### 전환 시각의 오른쪽 행

같은 시각의 두 행 중 왼쪽은 전환 전, 오른쪽은 전환 직후의 값입니다. 직렬 저항이 없는 사인 전압원이 ESR 없는 커패시터 하나의 전압을 계속 정하면, 전류계가 있든 없든 오른쪽 전류는 그 순간의 전압 기울기로 구합니다. 전류계 없이 직결했을 때도 왼쪽 행의 적분값과 조금 다를 수 있습니다. 예를 들어 10 V(첨두값)·1 kHz 전원에 1 µF와 정류기 부하를 병렬로 연결하면 0.5 ms 부근에 다이오드가 꺼질 때 커패시터 전류는 약 −62.832 mA입니다. 전원 영점이 해석 격자 사이에 있거나 `batch`의 `commonUntil_s`에서 병렬 부하 저항을 바꿔도 같은 규칙을 씁니다.

오른쪽 행은 다음 구간의 평균과 RMS 계산에 들어갑니다. 같은 전기 블록을 짧은 탐침 없이 전환 순간에 바로 풀 수 있게 되면 인덕터 등 다른 소자의 오른쪽 값도 달라질 수 있습니다. 이 값을 읽는 제어와 이후 파형에도 영향을 줄 수 있습니다.

### 파형을 SVG로 저장하기

벅의 출력 전압과 PWM 게이트를 처음 200 µs 동안 같은 시간축으로 그립니다. 파형과 그림은 새 폴더 `plot-work`에 저장합니다.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $work = (New-Item -ItemType Directory -Path plot-work).FullName
    Invoke-LitzSim run examples/buck.litzsim "$work/demo.litzwave"
    Invoke-LitzSim plot "$work/demo.litzwave" "$work/report.svg" --panel VC_V --panel PWM_out --from 0 --to 2e-4
}
```

- `run` 또는 `runs`의 `channels`에서 신호 이름을 확인합니다. [실행 기록](runs.md#실행-기록)에 `resultError`가 있으면 해당 파형 파일이 없거나 손상된 것이므로 다른 실행을 고릅니다. 같은 패널에는 `--panel a,b`처럼 쉼표로 구분하고, 패널을 위에서 아래로 추가할 때마다 `--panel`을 반복합니다. 한 패널만 그리면 `--channels a,b`도 쓸 수 있습니다. 두 옵션을 섞을 수 없습니다.
- `--from`과 `--to`는 초 단위입니다. 생략한 쪽은 첫 기록 또는 마지막 기록 시각을 씁니다. 기록 범위 안에서 원본 행이 하나 이상 들어가는 구간을 고릅니다. 끝 시각은 시작 시각보다 늦어야 합니다. 파형 전체에 기록 시각이 하나뿐이면 양 끝을 그 시각으로 둘 수 있습니다. 양 끝에서 `wave`와 같은 기준으로 십진수 반올림 차이를 허용합니다.
- `wave`처럼 파형 파일이나 [실행 폴더](runs.md)를 받습니다. 진행 중이거나 중지된 실행은 공개된 기록까지만 그리고 `complete: false`와 `writtenTime`을 반환합니다. 실패한 실행과 아직 기록이 없는 실행은 그릴 수 없습니다. 파일을 직접 지정하면 실행 상태를 알 수 없어 `complete: true`로 표시합니다.
- [파형 화면](waveform.md)은 시간축을 확대해도 전체 기록 기준의 자동 세로축을 유지합니다. 보고서 그림은 **선택 구간의 최소·최대**에서 위아래로 폭의 5%씩 여백을 둡니다. 상수는 절댓값의 10%씩, 0은 ±1입니다. 시간축 눈금은 맨 아래에만 표시합니다.
- 출력 이름은 소문자 `.svg`로 끝나야 합니다. 같은 이름의 파일은 새 그림을 다 쓴 뒤 원자적으로 교체합니다. 응답에는 패널별 신호(`panels`), 중복을 뺀 `channels`, `timeRange`, `writtenTime`, `complete`, `width`, `height`, `bytes`, `warnings`가 들어 있습니다.

### 변압기 부하와 등록 CLLC 예제

[변압기 부하 예제](../../examples/ideal-transformer.litzsim)는 플러그인의 예제 목록에 포함됩니다. 플러그인에서 파일을 열고 실행하거나 `litzsim run examples/ideal-transformer.litzsim transformer.litzwave`로 실행합니다. `litzsim measure transformer.litzwave --channel VM1_V --channel AM1_A --from 0 --to 4e-6`로 2차의 8 V와 4 A를 확인할 수 있습니다. 회로 편집기의 [수동 소자]에서 이상 변압기를 배치하고, 더블클릭해 양수 권수비(1차 ÷ 2차)를 편집합니다. 두 권선의 점은 `p1`과 `p2` 쪽에 표시됩니다. 점 극성을 바꾸려면 해당 권선의 배선을 맞바꿉니다.

[등록 CLLC 운전점](../../examples/reference/cllc.litzsim)도 CLI에서 2.5 ns 스텝으로 20 µs까지 실행할 수 있습니다.

### 소자별 파형 기록

소자별 전압·전류 기록은 처음에 꺼져 있습니다. 기록을 켜면 각각 `<ID>_V`, `<ID>_A` 채널을 추가합니다. 전압은 첫 단자 전위에서 둘째 단자 전위를 뺀 값이고, 전류는 첫 단자로 들어가는 방향이 양수입니다.

| 소자 | 전압 기록 | 전류 기록 |
| --- | --- | --- |
| 직류·사인 전압원, 저항, 가변저항, 인덕터, 커패시터, 시간 제어 스위치 | p−n | p→n |
| 다이오드 | 애노드−캐소드 | 애노드→캐소드 |
| N채널 MOSFET | 드레인−소스 | 드레인→소스 |
| 접지, PWM, 전압계, 전류계, 노드 전압계 | 해당 없음 | 해당 없음 |

전압원과 커패시터 기록은 내부 저항이나 ESR을 포함한 외부 단자 기준입니다. 계기의 고유 채널은 항상 기록됩니다.

[회로 파일의 기록 필드](file-format.md#기록-필드)를 참고합니다.

### 출력 미리보기

상주 CLI의 `sourcePreview` 요청에는 `partId`와 작업본 `document` 또는 회로 경로 `file`을 보냅니다. `partId`에는 `X1/REF`처럼 블록 안 소자의 경로도 쓸 수 있습니다. 블록마다 다른 PWM을 따르는 소자는 정의만 열면 `reason: "clockInputUnresolved"`로 거절하므로 이 경로로 조회합니다. 응답의 `points`는 `[시각(초), 값]` 쌍이며, `events`는 표시할 사건의 `time`(초)과 `kind`를 담습니다. `unit`은 전압 `V`, 제어 출력 `1`, 스위치 상태 `state`(열림 0, 닫힘 1)입니다. `holdSamples`가 참이면 각 값을 다음 점까지 유지하고, `decimated`가 참이면 제어 샘플 일부가 생략되었습니다.
