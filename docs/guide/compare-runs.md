# CLI로 해석 결과 비교하기

해석 간격을 고를 때는 같은 회로에서 간격만 바꿉니다. 운전점을 고를 때는 고속 모델로 후보를 좁힌 뒤 같은 조건을 스위칭 모델로 확인합니다. 두 경우 모두 행 번호 대신 **같은 채널과 시간 구간**을 맞춰 비교하세요.

[빠른 시작](../../README.md#cli-빌드와-빠른-시작)처럼 PowerShell 7에서 `$cli`와 두 함수를 준비합니다. 새 폴더에 필요한 예제 파일을 복사하고 그 폴더에서 실행하세요. JSON은 UTF-8로 저장합니다.

## 해석 간격을 줄여 가며 비교하기

[불연속 전도 부스트](../../examples/boost-dcm.litzsim)의 기동 60 µs 동안 출력 전압 평균과 다이오드 전류 최댓값을 비교합니다. 다음 내용을 `setup.json`으로 저장합니다. 사본에서 D1 전류 기록을 켭니다. 최상위 숫자 변수 `dt`에 초 단위 값을 넣고 해석 간격을 [수식](file-format.md#변수와-수식)으로 지정합니다.

```json
[
  {"op":"setRecording","id":"D1","quantity":"current","enabled":true},
  {"op":"setVariable","name":"dt","value":1e-7},
  {"op":"setSimulation","key":"timeStep_s","value":"dt"}
]
```

다음 조건 목록을 `steps.json`으로 저장합니다. 100 ns에서 두 번 절반으로 줄입니다.

```json
{
  "version": 1,
  "targets": {"h": {"op":"setVariable","name":"dt"}},
  "cases": [
    {"caseId":"h100","values":{"h":1e-7}},
    {"caseId":"h50","values":{"h":5e-8}},
    {"caseId":"h25","values":{"h":2.5e-8}}
  ],
  "measures": [
    {"id":"avg","channel":"VC_V","stat":"average","from_s":0,"to_s":0.00006},
    {"id":"peak","channel":"D1_A","stat":"maximum","from_s":0,"to_s":0.00006}
  ]
}
```

```powershell
& {
    $file = (New-LitzSimCopy boost-dcm.litzsim steps-work axis.litzsim).FullName
    $rev = (Invoke-LitzSim inspect $file --json --only revision).revision
    $edited = Invoke-LitzSim apply $file --expect $rev --ops setup.json --only receipt
    $after = $edited.receipt.afterRevision
    $steps = Invoke-LitzSim batch $file --cases steps.json --jobs 1
    if ($steps.baseRevision -ne $after) { throw '실행한 회로가 편집 직후와 다릅니다.' }
    $steps.rows | Format-Table caseId,status,applied,resolvedSimulation,measures
    foreach ($row in $steps.rows) {
        if ($row.status -ne 'completed' -or !$row.runDirectory) { throw "조회할 수 없는 조건 $($row.caseId)" }
        Invoke-LitzSim status $row.runDirectory
        Invoke-LitzSim wave $row.runDirectory --channel D1_A --from 0 --to 0.00001 --pixels 500
    }
}
```

같은 폴더에서 다시 실습할 때는 `steps-work`를 새 이름으로 바꾸세요. 실패한 행은 [일괄 실행](cli.md#운전점-일괄-실행)의 `stage`와 `error`를 확인하세요.

1. `applied.h`는 변수에 넣은 값입니다. 수식을 계산한 요청 간격은 `resolvedSimulation.timeStep_s`입니다. 이 예에서는 식이 `dt`여서 두 값이 같습니다.
2. 각 [실행 기록](runs.md#실행-기록)의 `status` 응답에서 `integrationStep.requested_s`와 `integrationStep.applied_s`를 대조합니다. 캐리어 주기에 따라 요청 간격을 더 나눌 수 있습니다. 여기서는 적용 간격도 100, 50, 25 ns입니다. `warnings`와 한계에 걸린 제어 블록(`limits.blocks`)도 함께 확인하세요.
3. `measures.avg`는 약 76.503 → 76.504 → 76.504 V이고 `measures.peak`는 세 번 모두 약 8.64 A입니다. `wave`의 `channels[0].points`에서 시각(`t_s`)과 전류(`value`)를 따라 첫 10 µs 안에 약 2.7 µs에 전류가 8.64 A로 뛰었다가 7.8 µs 부근까지 줄어드는 구간이 한 번씩 보이는지 확인합니다. 다른 주기도 같은 길이로 나눠 도통 횟수와 시작·끝 시각을 비교하세요. 화면용으로 추린 점 수나 같은 시각의 두 행만으로 소자별 전환 횟수를 셀 수는 없습니다.

**두 간격에서 답이 같아도 같은 짧은 도통을 놓쳤을 수 있습니다.** [간격 경고](cli.md#해석-간격-안내)가 사라지는 시점과 결과 변화가 작아지는 시점도 다릅니다. 예상한 전환이 보이는지 살피고 간격을 더 줄여 평균과 피크를 함께 확인하세요. 해석 격자에 맞춰 갱신하는 제어기는 갱신 시각도 달라질 수 있습니다.

이 예제는 기록 간격(`outputStep_s`)을 생략해 전환을 포함한 모든 해석점을 저장합니다. 따로 지정하면 각 조건에서 요청 해석 간격의 양의 정수배여야 합니다. [전환을 찾아도](cli.md#짧은-펄스가-보이지-않을-때) 도통 구간 안에 기록 표본이 없으면 그 사이의 피크는 파형에 나타나지 않습니다.

## 빠른 모델로 탐색하고 정밀 모델로 대조하기

[고속 OBC](../../examples/obc-fast.litzsim)와 [스위칭 OBC](../../examples/obc-switch.litzsim)를 함께 복사합니다. 두 파일은 직접 관리합니다. 지령과 변경 시각, 부하, 제어기 설정과 초기 운전점을 맞추세요. 고속 모델은 평균 PFC와 6 A 부근에서 보정한 선형 EDF를 쓰므로 스위칭 모델의 순간 전류와 전압을 그대로 옮길 수 없습니다.

4 ms에 충전 지령을 6 A에서 6.5 A 또는 7 A로 올립니다. 다음 내용을 `demand.json`으로 저장합니다.

```json
{
  "version": 1,
  "targets": {"amps":{"op":"setParameter","in":"CLLC","id":"Demand","key":"after"}},
  "cases": [
    {"caseId":"a65","values":{"amps":6.5}},
    {"caseId":"a70","values":{"amps":7}}
  ],
  "measures": [
    {"id":"avg","channel":"Bat_A","stat":"average","from_s":0.007,"to_s":0.008}
  ]
}
```

고속 모델의 7–8 ms 평균은 각각 약 6.52 A와 7.01 A입니다. 목표 7 A에 가까운 두 번째 행(`a70`)만 `final.json`에 저장하고 스위칭 모델로 다시 풉니다. 두 모델에서 이 행이 모두 완료되고 실행 폴더가 있을 때만 측정합니다.

다음 블록을 한 번에 실행하세요. `obc-work`가 이미 있으면 복사 전에 멈춥니다. 다시 실습할 때는 새 폴더 이름을 쓰세요.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $file = New-LitzSimCopy obc-fast.litzsim obc-work obc-fast.litzsim
    $work = $file.DirectoryName
    $switch = (Get-Item -LiteralPath obc-switch.litzsim).CopyTo("$work/obc-switch.litzsim")
    $fast = Invoke-LitzSim batch $file.FullName --cases demand.json --jobs 1
    $fast.rows | Format-Table caseId,status,measures
    $candidate = $fast.rows[1]
    if ($candidate.caseId -ne 'a70' -or $candidate.status -ne 'completed' -or !$candidate.runDirectory) {
        throw '고속 모델의 a70 조건을 조회할 수 없습니다.'
    }

    $list = Get-Content -Raw demand.json | ConvertFrom-Json
    $list.cases = @($list.cases[1])
    $final = New-Item -ItemType File -Path "$work/final.json" -Value ($list | ConvertTo-Json -Depth 8)
    $sw = Invoke-LitzSim batch $switch.FullName --cases $final.FullName --jobs 1
    $selected = $sw.rows[0]
    if ($selected.caseId -ne $candidate.caseId -or $selected.status -ne 'completed' -or !$selected.runDirectory) {
        throw '스위칭 모델의 a70 조건을 조회할 수 없습니다.'
    }
    foreach ($row in @($candidate, $selected)) {
        Invoke-LitzSim measure $row.runDirectory --channel Bat_A --from 0.007 --to 0.008
    }
}
```

두 실행 모두 `completed`이고 `measure`의 `complete`가 참이며 `writtenTime`이 0.008초까지 왔는지 확인합니다. 고속, 스위칭 순으로 나온 `channels[0]`에서 평균(`average`)을 읽고 리플(`maximum` − `minimum`)은 직접 계산합니다.

| 7–8 ms의 배터리 전류 | 고속 | 스위칭 |
| --- | ---: | ---: |
| 평균 | 약 7.009 A | 약 7.000 A |
| 최대−최소 | 약 0.076 A | 약 10.07 A |

평균은 가까워도 고속 모델에는 스위칭에 따른 정류 전류 맥동이 빠집니다. **리플로 후보를 고른다면 처음부터 스위칭 모델을 쓰세요.** 표는 각 파일의 기본 기록 간격(고속 1 µs, 스위칭 0.2 µs)으로 잰 값입니다.

[OBC 대조 실험](../spikes/2026-12-26-long-run-cost.md#고속-탐색과-정밀-대조)(커밋 `ac5dea5f`, 240 V 실효값·50 Hz, 배터리 400 V, 4 ms에 6 → 7 A, 종료 8 ms)에서도 위 리플 차이가 났습니다. 이때 `X2/AVG_out`을 1 µs 간격으로 보간하고 중심 100 µs 평균을 내어 6.1 A에서 6.9 A까지 걸린 시간을 따로 쟀습니다. 고속 약 653 µs, 스위칭 약 611 µs로 고속 쪽이 42 µs 더 길었습니다. 이 조건에서 관측한 차이이므로 상승시간이 비슷한 후보는 모두 스위칭 모델로 다시 확인하세요.

### 기동 구간을 공유할 수 있을 때

한 회로에서 기동 뒤 고정 저항만 바꾼다면 조건 목록 맨 위의 `version`과 같은 수준에 `commonUntil_s`를 지정합니다. [저항 분기 예제](cli.md#공통-구간-뒤-분기-실행)처럼 0과 종료 시각 사이의 적용 해석 격자점을 고릅니다. 그때까지 원래 저항으로 한 번 풀고 이후 각 행의 값으로 이어서 풉니다. 생략하면 처음부터 각 행의 값을 씁니다.

회로 구성, 초기조건, 제어와 해석·기록 설정이 같아야 합니다. 대상은 고정 저항의 `resistance_ohm` 또는 이 값에만 쓰는 기존 변수이며 모든 사용처에서 양의 유한한 저항값이어야 합니다. 위 두 예의 해석 간격이나 충전 지령은 분기할 수 없습니다. 두 모델 사이에 기동 상태를 넘기거나 이전 실행을 다음 목록에서 이어 쓰는 기능도 없습니다.
