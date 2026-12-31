---
name: "회로 편집·해석"
description: "저장된 .litzsim 회로를 편집하고 회로도를 SVG로 저장하며 시뮬레이션을 실행해 파형을 측정합니다."
---

플러그인 설치 폴더의 `litzsim.exe`를 절대 경로로 호출한다. PowerShell에서는 다음과 같이 실행한다.

```powershell
$cli = '{{pluginDirectory}}/bin/litzsim.exe'
& $cli --help
```

대화 중 플러그인이 업데이트되어 실행 파일을 찾지 못하면 이 SKILL.md를 다시 읽어 새 경로를 확인한다. 설치 폴더의 파일은 읽거나 실행만 한다. 예제는 작업 폴더에 복사한 뒤 사본을 고치고 결과도 작업 폴더에 저장한다.

저장된 회로만 다룬다. `inspect`로 소자·단자·revision을 확인하고 편집은 CLI 연산으로만 한다.

경로를 모르면 Litzio 비서 도구 `invoke_plugin_operation`으로 `local.litzsim.list-open-circuits`를 빈 입력 `{}`으로 호출한다. 결과는 최근 조작 순이다. 대상이 여러 개라 식별하기 어렵거나 목록이 비어 있으면 사용자에게 대상을 확인한다. 대상의 `dirty`가 참이면 사용자에게 저장을 요청한 뒤 진행한다.

명령 목록은 `--help`, 입력 형식과 예제는 각 명령의 `--help`를 따른다.

## 실행과 결과 보관

- 단일 분석은 사용자 회로에서 `start FILE`로 실행한다. 회로 옆 `runs/<회로 이름>/<runId>/`에 남는다. 회로별 자동 정리 한도는 최근 10개·합계 2 GB다.
- 값 탐색은 작업 폴더의 새 하위 폴더에 회로만 복사해 `run FILE OUT`(새 파일, 소문자 `.litzwave`)이나 `batch`로 한다. 여러 실행을 남기는 계단 응답 전후 비교도 사본에서 한다. AC 스윕은 회로별 최근 측정 10개에 따로 보관하므로 원본에서 바로 측정할 수 있다.
- 사본에서 정착 구간을 정하고 찾은 값을 원본에 적용한 뒤 **마지막 한 번만** `start`로 실행한다. 저장 설정을 유지하며 해석을 연장하려면 대신 한 조건짜리 `batch`의 `simulation.stopTime_s`를 쓴다.
- 운전점 비교는 원본에 `batch FILE --cases CASES.json`을 **한 조건씩** 실행한다. 조건마다 같은 목록에 쌓이므로 **다음 접수 전에** `name RUN_DIR "조건"`으로 구분한다. 이름을 붙이면 자동 정리되지 않으므로 구분할 때만 쓴다.
- 변경 전후 수치를 함께 알린다. 같은 `simulationRevision`과 측정 구간의 기존 기록이 없으면 변경 전 값은 사본에서 측정했다고 밝힌다. 적용·추천 결과는 `runs FILE`에 남은 파형에서 읽고 어느 회로의 목록에 남았는지 알린다. 미적용 후보는 그 사실과 결과 파일 위치를 밝힌다. 접수·조회 실패는 오류를 알린다.
- 실행이 모두 끝나면 답에 필요한 사본과 결과는 남기고 직접 만든 불필요한 시험 파일만 치운다. 사용자 파일과 사용자의 `runs/`는 지우지 않는다.

빈 작업 폴더에서 동봉된 벅 회로의 출력 전압을 1~1.2 ms 구간에서 측정하는 예다. `start`는 바로 반환한다. 완료 뒤 채널 이름과 단위는 `runs FILE`에서 같은 `runId`의 `channels`로 확인한다. 실행 ID는 회로마다 겹칠 수 있어 후속 명령에는 응답의 `runDirectory`를 쓴다.

```powershell
Copy-Item '{{pluginDirectory}}/examples/buck.litzsim' .
& $cli inspect buck.litzsim --json --only revision
$run = & $cli start buck.litzsim | ConvertFrom-Json
if (!$run.ok) { throw $run.error }
do {
    Start-Sleep -Milliseconds 200
    $status = & $cli status $run.runDirectory | ConvertFrom-Json
    if (!$status.ok) { throw $status.error }
} while ($status.state -in 'running','stopping')
if ($status.state -ne 'completed') { throw $status }
$list = & $cli runs buck.litzsim | ConvertFrom-Json
$entry = $list.runs | Where-Object runId -eq $run.runId
$channel = $entry.channels.name | Where-Object { $_ -eq 'VC_V' }
if (!$channel) { throw 'VC_V' }
& $cli measure $run.runDirectory --channel $channel --from 0.001 --to 0.0012
& $cli schematic buck.litzsim circuit.svg
& $cli plot $run.runDirectory wave.svg --panel $channel --from 0.001 --to 0.0012
```

`failed`나 `canceled`이면 완료로 보고하지 않는다. `run`은 목록에 남지 않으며 응답의 `channels`와 `waveFile`로 측정한다.

## 회로 편집

보고서에 넣을 회로도는 `litzsim schematic FILE OUT.svg [--in NAME] [--issues]`로 저장한다. 같은 이름의 파일은 덮어쓰므로 출력 경로를 확인한다. 정의 내부를 그릴 때는 `--in`에 정의 이름을 쓴다. `--issues`는 진단 상자를 추가한다. 응답에서 `file`, `width`, `height`, `revision`을 확인하고 `warnings`에 짝 없는 라벨이나 배선·겹침 문제가 있으면 알린다.

빈 회로 파일은 `litzsim serve`의 표준 입력에 `{"op":"create","file":"circuit.litzsim"}`을 한 줄로 보내 만든다. 응답의 `revision`을 `apply`에 쓴다.

더하기·빼기에는 `sum`, 곱하기와 나누기에는 `multiply`, 상수배에는 `gain`을 먼저 쓴다. `multiply`의 `inputs`에는 입력마다 `*`나 `/`를 순서대로 적는다. `**/`는 `in1×in2÷in3`이며, 나눗셈은 `{"op":"add","type":"multiply","inputs":"*/"}`로 추가한다. 제어 오차(지령 − 귀환)는 반드시 `sum`으로 만든다. 수식 블록으로 오차를 만들면 계단 응답·PI의 AC 스윕·튜닝이 루프를 찾지 못하므로(`missingSum`), `mathFunction`은 `(Vpeak*sin(x3)-x2)/x1`처럼 전용 블록으로 만들면 더 복잡해지는 식에 쓴다.

새 PI와 적분기는 한계 없이(`min` `"-inf"`, `max` `"inf"`) 시작한다. 듀티나 주파수, 전류 지령을 내는 PI에는 `min`과 `max`를 뒤에서 쓸 수 있는 범위로 정한다. 정하지 않으면 PWM이 제한하는 동안에도 적분값이 계속 쌓인다.

회로를 만들거나 소자를 추가할 때 초기값은 0으로 두고 예제의 초기값을 그대로 옮기지 않는다. 인덕터 전류, 공진 전류·전압, 자화 전류는 정상상태 값을 계산해 넣지 말고 0에서 실행해 정착한 구간을 본다. 사용자가 초기값을 지정하면 그 값을 쓴다. 전압원이나 배터리에 병렬로 연결한 커패시터는 전원 전압으로 맞춘다. DC 링크·출력의 큰 커패시터 전압과 제어기 시작값(PI 적분값, 듀티, 주파수)은 충전 시간을 줄이거나 기동 과전류를 피할 때만 설정하고 값과 이유를 사용자에게 알린다. 스위칭 주파수를 내는 제어기는 예외로, 시작값이 0이면 최저 주파수로 기동해 과전류가 나므로 운전 주파수 근처로 둔다. 스위치에 병렬 커패시터(Coss)가 있는 회로를 0에서 시작하면 첫 전환에서 스위치 전류가 켜지는 순간과 바로 이어지는 표본에서 매우 크게 나올 수 있다. 남은 전압이 켜진 스위치로 바로 방전된 값이므로 초기값을 바꾸지 말고 정착한 구간에서 전류를 읽는다.

회로를 만들거나 크게 고치기 전에 동봉 CLI의 `layout --help`에서 배치 규칙 8개를 읽고, 거기에 적힌 본보기 중 만들 회로와 가장 비슷한 예제 하나를 본다. 본보기는 `{{pluginDirectory}}/examples/`에 있다. `& $cli inspect '{{pluginDirectory}}/examples/obc-fast.litzsim' --json --in PFC --only document`의 `document.layout`에서 격자 좌표와 방향을 읽고(최상위 도면은 `--in` 없이), 그림을 볼 수 있으면 `schematic`으로 저장해 함께 본다. 묶음의 자리, 블록 간격, 라벨 방향을 따라 하되 부품 값과 초기값은 옮기지 않는다. 본보기 파일은 읽기만 한다.

편집 뒤 `layout FILE --json`의 `quality` 또는 `apply`의 `layout.quality`를 읽는다. `issues`의 겹침 대상을 찾아 배치를 고치고, `labelCandidates`에서 교차가 많거나 긴 신호 배선을 찾아 라벨로 이을지 검토한다. `quality.findings`는 배치를 고칠 곳이다. `farApart`는 `pins`의 두 부품과 그 뒤의 묶음을 당기고, `labelDetour`는 라벨을 단자 쪽으로 뒤집어 같은 높이에 옮기고(돌리지 않은 라벨의 단자는 배치 좌표에서 1격자 아래다), `jog`는 `offsetGrid`만큼 옮겨 가로로 가는 선이면 행을, 세로로 가는 선이면 열을 맞추고, `railStep`은 두 전력선의 높이를 맞춘다. 고친 뒤 다시 계산한다. 목록이 비거나 남길 이유가 있는 항목만 남으면 그 이유를 사용자에게 설명하고 멈춘다. 이때는 `move`·`rotate`·`mirror`만 쓰고 연결과 값은 바꾸지 않는다. 소자를 옮겨도 `simulationRevision`은 그대로여야 한다. 사용자가 직접 그린 부분은 요청받지 않았으면 옮기지 않는다.

`parts`에서 전체 소자 종류를 찾고 `parts TYPE`에서 단자와 정해진 단위(`pins`의 `unit`), 새 소자의 파라미터, 단위, 기록과 부호 규약을 확인한다. `inspect FILE --json`의 `pinNets`는 저장 네트이고 `resolvedPinNets`는 라벨을 합쳐 해석에 쓰는 네트다. 이상 변압기의 권수비와 점 단자는 `transformerConventions`에서 확인한다. 실패하면 `error`의 단자·소자 종류·파형 채널 후보 또는 `recordable`과 `alwaysRecorded`를 확인한다.

NMOS의 바디 다이오드는 기본으로 0 V부터 도통한다. 데드타임이나 역방향 도통의 전압 강하와 손실을 물으면 NMOS의 `bodyDiodeForwardVoltage_V`에 소자의 순방향 전압(예: 0.7)을 적고, 병렬 다이오드를 따로 그리지 않는다. 값을 적은 NMOS에 병렬 커패시터(Coss)가 있으면 영전압 전환에서도 켜질 때마다 그 스위치와 커패시터의 전류가 켜지는 순간의 행에 매우 크게 기록될 수 있으므로, 그 전류의 최댓값·평균·RMS 대신 직렬 인덕터의 전류나, 인덕터와 직렬로 둔 전류계의 전류를 읽는다. 스위치와 커패시터 사이에 둔 전류계에는 같은 큰 값이 기록된다.

제어 배선은 `inspect FILE --json --only signalFlow`로 출력 단자에서 입력 단자들까지 따라간다. `inspect`, `layout`, `apply`의 `--only`에는 `quality,issues`처럼 최상위 필드 이름을 쉼표로 구분해 넘긴다. 편집 뒤 영수증과 새 문서 revision만 필요하면 `apply`에 `--only receipt`를 붙인다.

입력 샘플링을 따르는 PI·적분기의 갱신 시점은 `layout FILE --json --only inheritedClocks`로 확인한다. `state`가 `unresolved`이면 `pin`에 나온 단자(예: `I.in`)의 신호 연결을 확인한다. `inactiveDriver`이면 `driver`의 상태를 확인한다. `algebraicLoop`와 `clockedFeedback`이면 `blocks`의 고리와 후자의 `source`를 확인한다. `definitionOnly`의 `update`는 바깥 입력을 반영하지 않은 정의 안의 결과다. 항목이 없거나 모르는 상태이면 갱신 시점을 단정하지 않는다.

PWM과 다른 고정 주기로 표본을 잡는 샘플러는 `soc`의 `frequency_Hz`와 `phase_deg`에 숫자 대신 회로 변수나 수식(`"fsw"`, `"360/4"`)을 적을 수 있다. `sampleClock`에는 숫자만 적는다. 샘플러의 **샘플링 시점**이 **고정 주파수**일 때만 **값을 변수로 만들기…**와 **스윕 → 바꿀 값**에서 **주파수**(Hz)와 **위상**(°)을 고를 수 있다. 편집과 스윕에서 한 값만 바꾸려면 `setParameter`의 `key`에 `soc.frequency_Hz` 또는 `soc.phase_deg`를 쓴다.

샘플러의 `soc`와 PI·적분기·계단·램프의 `sampleClock`이 따르는 PWM은 서브회로 경계를 넘을 수 있다. `pwm`에는 같은 도면의 `DPWM1`, 블록 안의 `X2/DPWM1`, 정의 안에서만 쓰는 시계 입력 `@sync` 중 하나를 적는다. `createSubcircuit`은 이 값을 알아서 맞추므로 제어기만 묶거나 PWM만 묶어도 된다. 화면에서는 `@sync`가 **블록의 시계 입력 sync**로, 블록의 `clockInputs`가 블록의 톱니 또는 `Enter`로 여는 팝업의 **따르는 PWM**으로 보이므로 사용자에게는 이 이름으로 설명한다. 블록이 따르는 PWM은 `{"op":"setClockInput","id":"X1","input":"sync","pwm":"X2/DPWM1"}`로 바꾸고, `inspect`의 `subcircuits.이름.clockInputs`와 `instances`의 `clockInputs`에서 확인한다. 거절되면 `error.reason`과 `validClockTargets`(고를 수 있는 PWM)를 읽고 고친다. 거절을 피하려고 `sampleClock`을 지우거나 고정 주파수로 바꾸면 표본 시각이 달라지므로 사용자에게 먼저 확인한다.

노드 전압계의 연결별 기록은 `parts voltageProbe`의 `recordingCases`에서, 연결이 확인된 기록 오류의 채널 이름과 단위는 `alwaysRecordedChannel`에서 확인한다. 전달함수는 `defaultParameters`의 수식으로 시작하거나, `parameters`의 `usedWhen`에 따라 분자와 분모 계수 쌍을 사용한다.

차단 주파수나 영점·극점으로 지정할 때는 `lowPassFilter`, `notchFilter`, `prController`, `type2`, `leadLag`의 `parts TYPE`에서 필드와 단위를 확인한다. PR의 공진 폭은 rad/s, 나머지 주파수와 노치 폭은 Hz다. 변수와 식은 원문으로 넣고 `inspect --json --only transferFunctions`에서 계산한 계수를 확인한다. Type II는 내부 PI와 최종 출력에 `min`, `max`를 적용한다. 계수는 한계가 작동하지 않을 때의 식이다. 기존 전달함수를 임의로 변환하지 않는다. 저장하면 v37이 되어 이전 실행기에서 열 수 없다.

고정 주파수 PWM 하나와 상수·계단 지령 또는 저항 부하에서는 `step-response FILE --preview`로 후보와 리비전을 확인하고 `step-response FILE`로 기본 계단을 실행한다. 전후 비교는 사본에서 편집 연산 배열을 `compareOps`에 넣고 `step-response FILE --request step.json --expect REV`로 피크·정착 시간과 경고를 확인한다. 보상기가 여럿이면 `blockId`, 정의 안의 편집이면 `in`을 함께 준다.

계단 지령의 전후 값은 `stimulus.before`와 `stimulus.after`로 바꿀 수 있다. 부하 시험은 블록의 변경 후 값을 처음부터 유지한다. 제외·거절 사유는 미리보기의 `excluded[].reason`, 실패 응답의 `error.reason`과 `error.excluded[].reason`에서 확인한다.

## 실행 기록과 파형

지난 실행이 무엇을 바꾼 것인지는 `runs FILE`의 `previous.changes`(앞 실행과 비교)와 `runs FILE --current`(저장된 회로와 비교)로 확인한다. `previous.unavailable`이 있으면 비교하지 못한 것이므로 값을 추측하지 않는다. `runs FILE`에서 `resultError`가 있는 기록은 `rows`·`timeRange`·`channels`가 없고 그 실행의 파형을 읽을 수 없으므로 다시 실행하거나 다른 실행을 쓴다. `name RUN_DIR ""`로 이름을 지워도 고정했거나 안쪽에 `runs`가 있으면 자동 정리되지 않는다. 화면에서는 파형 머리의 실행 기록 단추를 누르면 같은 비교와 이름 칸이 있는 표가 열린다.

실행 폴더의 회로 사본을 다시 실행하면 안쪽 `runs`에 따로 결과가 쌓인다. 안쪽에 `runs`가 있는 실행은 회로별 최근 10개·2 GB 한도에서 빠지며, `delete`는 `runHoldsRuns`로 거절한다. 빈 폴더, 링크, 일반 파일, 읽을 수 없는 항목도 보호한다. 안쪽 실행을 다 지워도 잠금 파일과 순번, 스윕 표가 남을 수 있다. 안쪽 실행이 끝났고 필요한 결과가 없을 때만 사용자가 안쪽 `runs` 폴더를 직접 지운 뒤 다시 시도할 수 있다고 안내한다. 링크이면 링크만 제거하도록 안내한다.

쌓인 실행 결과는 `clear FILE|DIR`로 확인하고 비운다. 이 명령만으로는 지우지 않는다. 회로별 `runs`·`removeBytes`와 전체 `removeRuns`·`removeBytes`를 사용자에게 보여 되돌릴 수 없다고 알리고, **사용자가 지우겠다고 답한 뒤에만** 같은 옵션에 `--expect REV`(응답의 `revision`)를 붙여 실행한다. 디스크가 부족하거나 정리를 제안하고 싶어도 먼저 묻는다. `runsChanged`이면 새 대상을 다시 보여 확인받는다. 마지막 실행까지 지우는 `--include-last`는 사용자가 원할 때만 쓴다. `left`와 `problems`에 나온 이유는 그대로 알리고 폴더를 직접 지우지 않는다. 화면에서는 시작 화면의 **저장 공간**이나 파형 탭 실행 목록의 **이 회로 비우기…**에서 한다.

실행을 거절하면 `error.reason`을 확인한다. 배선 충돌(`multipleSignalOutputs`, `mixedTerminalDomains`, `injectionRequiresSignal`)과 이상 전압 루프(`idealVoltageLoop`)는 `relatedIds`로 단자나 소자를 찾는다. 게이트 오류(`invalidGateDriver`, `invalidGateInverterInput`, `invalidGateLogicInput`)의 `relatedIds`는 게이트 단자와 잘못된 출력 순서이며, `chain`이 있으면 출력에서 게이트 방향으로 블록을 따라간다. 실행 설정(`invalidSimulationTime`, `invalidOutputStep`, `invalidOutputStart`), PWM 위치(`clockPositionOutOfRange`), 가변 저항(`invalidResistance`)은 `targetId`와 응답에 포함된 경우 `path`를 확인하고 `actual`을 `expected`의 범위나 배수 조건과 비교한다.

실행 뒤에는 `status RUN_DIR`이나 `run` 응답의 `limits.blocks`에서 한계에 걸린 블록을 확인한다. `untilEnd`가 있는 블록은 끝까지 제한돼 제어가 목표를 따르지 못한 것일 수 있으므로 사용자에게 알리고, `quantity`와 `min`·`max`를 보고 제어기 한계나 운전 범위를 점검한다. 기동 때만 걸린 것은 흔하다. `limits`가 없는 기록은 걸리지 않은 것이 아니라 알 수 없는 것이다. 같은 응답의 `recording`은 기록 방식이다. 있으면 같은 시각의 두 행은 사건 직전 값과 직후 값이다. `recording.keptChannels`의 채널은 왼쪽 행에 바로 앞 계산의 값이 남아 있을 수 있으므로 그 차이를 계단으로 설명하지 않는다. `recording`이 없는 이전 실행의 제어 신호는 모두 그렇다. 화면에서는 아래 상태 줄의 **한계에 걸림**을 누르면 같은 목록이 열린다.

실행이 거의 멈춘 듯 느리면 `status RUN_DIR`의 `warnings`에서 `comparatorChatter`를 확인한다. `partIds`의 비교기가 해석 간격 하나에서 5,000번 이상 전환한다는 뜻이며 실행 중에도 나온다. `stop RUN_DIR`로 중지할지 사용자에게 묻고, 변조 신호의 크기(DC 전압으로 나누었는지), 샘플링, 히스테리시스 순으로 점검한다. 해석 간격을 줄여도 없어지지 않는다. 화면에서는 알림과 아래 상태 줄의 **소자 ID 보기**로 같은 비교기를 찾는다.

보고서용 파형은 `litzsim plot WAVE_FILE|RUN_DIR OUT.svg --panel a,b [--panel c ...] [--from T0] [--to T1]`으로 저장한다. 같은 이름은 덮어쓰므로 경로를 확인한다. 그림 제목에는 회로 이름·실행 ID(파형 파일이면 파일 이름)와 시간 구간이 나온다. 단위가 다르면 패널을 나눈다. 한 패널은 `--channels a,b`로도 지정할 수 있다. 구간은 초 단위이며 생략하면 기록 전체다. 자동 세로축은 선택 구간 기준이다. 응답의 `panels`, `timeRange`, `writtenTime`, `complete`, `warnings`를 확인한다. 중지·진행 여부가 중요하면 실행 폴더를 입력하고, 미완료 그림은 기록 끝을 함께 알린다.

이상 직류 입력의 연속 도통 벅은 `average-buck FILE OUT`으로 새 평균 사본을 만든다. `comparison`의 주기별 최대 오차와 `warnings`를 알리고 리플·정밀 과도 응답은 원본에서 확인한다.

AC 스윕으로 주파수 응답을 측정하거나 보드선도를 해석하거나 루프 보상기를 조정할 때는 [AC 스윕과 루프 보상기 조정](ac-sweep.md)을 읽는다.
