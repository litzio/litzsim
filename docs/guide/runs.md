# 백그라운드 실행과 파형 조회

CLI에서 실행을 시작·조회·중지하고 완료된 실행을 보관하거나 정리하는 방법을 안내합니다.

[CLI 빌드와 빠른 시작](../../README.md#cli-빌드와-빠른-시작)을 참고합니다.

`start`는 저장한 회로 파일 옆 `runs/<회로 이름>/<runId>/`에 `circuit.litzsim` 스냅샷을 저장하고 별도 감독 프로세스를 띄운 뒤 바로 반환합니다. `runId`는 접수한 로컬 시각 `YYYYMMDD-HHMMSS`(예: `20261128-093015`)입니다. 같은 회로에서 같은 초에 다시 접수하면 `-1`, `-2`…를 붙입니다. 감독 프로세스가 이어서 해석 프로세스를 시작합니다. 응답의 `runDirectory`를 후속 CLI 호출에 넘기며, `pruned`는 이번 접수에서 [정리](#실행-보관과-정리)한 실행 ID 배열입니다. 같은 회로 파일의 실행이 진행 중이면 `runInProgress`를 반환합니다. 같은 폴더의 다른 회로 파일은 동시에 실행할 수 있습니다.

회로 이름은 파일에서 확장자를 뺀 이름입니다. 예를 들어 `buck.litzsim`의 실행은 `runs/buck/20261230-101500/`에 저장됩니다. 확장자를 뺀 이름이 비어 있거나 점이나 공백으로 끝나면 파일 이름 전체를 `~`로 감쌉니다. 예를 들어 `buck..litzsim`은 `runs/~buck..litzsim~/`에 저장됩니다. 이름 자체가 `~`로 시작하고 끝나는 경우나 CLI에서 다른 확장자의 회로를 읽은 경우도 같은 방식으로 구분합니다.

실행을 모두 마치고 `runs/buck/`을 지우면 고정하거나 이름을 붙인 결과, 스윕 기록과 실행 순번까지 사라집니다. 다음 실행에서 폴더를 다시 만듭니다. 이전 구조의 실행과 스윕은 목록에 나오지 않고 보관 한도에도 포함되지 않습니다. 프로그램은 이 기록을 옮기거나 지우지 않습니다.

## 여러 회로의 동시 계산

화면에서 시작한 계산은 같은 상주 연결(`serve`) 안에서 자리를 나눠 씁니다. 파라미터 스윕·일괄 실행·AC 스윕·계단 응답·응답 지도를 합쳐 논리 코어 수보다 하나 적은 수(최소 1개)까지 동시에 계산합니다. 여기에 단일 실행을 위한 자리가 하나 더 있습니다. 예를 들어 논리 코어가 12개이면 스윕 3개가 최대 11점을 함께 계산하고, 단일 실행을 포함해 최대 12개를 계산합니다. 단일 실행을 여러 개 시작하면 추가 실행도 이 한도에 포함됩니다.

여러 작업이 기다리면 작업마다 다음 한 점씩 차례를 받습니다. 대기 중인 점은 실행 기록을 만들지 않으며, 중지하면 그 점은 실행하지 않습니다. 단일 실행은 자리가 찼을 때도 상태 조회와 중지를 위해 먼저 `runId`를 받습니다. 이때 기존 기록 정리는 실행이 끝날 때까지 미룹니다. 대기 중에 중지하거나 연결을 닫아도 취소 기록을 포함해 [보관 한도](#실행-보관과-정리)를 적용합니다. 고정하거나 이름을 붙인 기록은 남습니다.

Windows에서는 계산 스레드의 CPU 우선순위를 낮추고 상태 조회·중지·편집·파형 읽기를 처리하는 스레드의 우선순위는 유지합니다. 별도로 실행한 CLI 명령은 이 연결의 한도에 포함되지 않습니다.

## 실행 기록

새 실행의 `status.json`과 `start`, `status`, `runs` 응답에는 실행 당시 문서 전체의 `revision`과 해석 입력의 `simulationRevision`이 함께 들어갑니다. 해석 revision은 배치·선 모양 등 표시 정보를 제외하고 정규화한 회로의 SHA-256입니다. 네트 ID와 기록 설정은 포함합니다. 두 값 모두 회로 파일에는 저장하지 않습니다.

0.17.0부터 기록한 실행과 AC 스윕은 파일 형식 버전만 올라가면 해석 revision이 유지됩니다. 변환 과정에서 소자 값이나 연결이 달라지거나 기본값이 새로 해석 입력에 포함되면 달라질 수 있습니다. 0.16.1 이하에서 기록한 해석 revision에는 당시 형식 버전이 반영되어 있어 같은 회로도 **이전 결과**로 표시될 수 있습니다.

화면에서 시작한 스윕을 포함해 측정 대상(`target`)이 있는 AC 스윕은 파일 형식 버전만 올라가면 응답 탭의 보드선도에는 현재 결과로 표시되지만, 응답을 전환하거나 보상기를 조정하려면 다시 측정해야 합니다.

`start`와 `batch`는 회로별 `runs/<회로 이름>/run-sequence.json`에 발급한 시각과 순번을 기록합니다. 개별 실행 폴더가 정리되거나 삭제돼도 그 번호를 다시 쓰지 않습니다. 로컬 시계가 뒤로 돌아가면 지금까지 발급한 가장 큰 순번 다음부터 붙입니다. 회로 파일마다 마지막으로 접수한 실행 ID도 이 파일에 남겨, 새 실행의 `status.json`에 앞 실행 `previous`를 기록합니다.

회로별 폴더의 잠금 파일(예: `runs/buck/admission.lock`, `runs/buck/buck.litzsim.active.lock`)과 실행 폴더의 `status.lock`은 실행이 끝나도 잠금에 다시 쓸 파일로 남습니다.
Windows의 `runDirectory`는 `\\?\`로 시작하는 verbatim 경로로 반환됩니다. 표시용으로 일반 경로가 필요하면 화면에서 변환할 수 있습니다.

Windows에서 공유 폴더의 실행 목록을 읽는 동안 `status.json` 교체가 일시적으로 거부될 수 있습니다. 이때 최대 4회 다시 시도하며, 그동안 해당 실행의 상태 조회나 중지 요청이 잠시 늦어질 수 있습니다.

[빠른 시작](../../README.md#cli-빌드와-빠른-시작)의 `$cli`와 두 함수를 준비하고 저장소 루트에서 다음 블록을 한 번에 실행하세요. `probe-work`가 이미 있으면 복사 전에 멈춥니다. 다시 실행할 때는 새 폴더 이름을 쓰세요.

```powershell
. {
    $probe = New-LitzSimCopy examples/buck-probe.litzsim probe-work buck-probe.litzsim
    $run = Invoke-LitzSim start $probe.FullName
}
```

시작에 성공하면 다음 블록으로 상태를 확인합니다. 첫 기록 전이면 잠시 뒤 이 블록만 다시 실행하세요. 긴 실행을 중지하려면 `Invoke-LitzSim stop $run.runDirectory`를 실행합니다.

```powershell
& {
    $status = Invoke-LitzSim status $run.runDirectory
    $status
    if ($null -ne $status.writtenTime) {
        Invoke-LitzSim wave $run.runDirectory --channel VP1_V --channel VC_V --from 0 --to 0.001 --pixels 800
    }
}
```

`runs DIR`은 회로 폴더의 실행을 시작 시각 `startedAt`의 최근 순으로 반환합니다. `runs FILE`처럼 회로 파일을 주면 그 파일에서 시작한 실행만 반환합니다. 각 항목은 `status`와 같은 필드, 시작 시각 `startedAt`(Unix ms), 실행한 회로 파일 이름 `circuit`, 고정 여부 `pinned`를 가집니다. 완료된 실행과 파형이 있는 진행 중 또는 중지된 실행에는 행 수 `rows`, 시간 범위 `timeRange`, 시간을 뺀 신호 `channels`(`name`, `unit`)가 더해집니다. 중지된 실행의 목록에도 `writtenTime`이 남고 `timeRange`의 끝은 그 시각입니다.

실행 목록과 지금 회로와의 비교, 일괄 실행·스윕의 진행 표는 다른 프로세스가 `status.lock`을 쥐고 있어도 기다리지 않고 마지막으로 기록된 `status.json`을 읽습니다. 잠긴 실행의 비정상 종료 여부는 잠금을 얻은 다음 목록 조회에서 확인합니다.

조건이 여러 개인 `batch`, 화면의 스윕, AC 스윕, 계단 응답처럼 묶음에 속한 실행에는 `grouped: true`가 붙습니다. 화면은 이 실행을 새 결과로 알리지 않습니다. 조건이 하나인 `batch` 실행에는 붙지 않습니다. `case.json`에 조건 수가 없거나 읽을 수 없으면 묶음으로 봅니다.

최종 파형 파일이 없거나 손상되어 요약을 읽을 수 없으면 `runs DIR`은 해당 실행만 건너뜁니다. `runs FILE`은 실행 상태와 회로 비교를 그대로 보여 주고 `rows`, `timeRange`, `channels`를 생략합니다. 대신 `resultError.target`에 `result.litzwave`, `resultError.code`에 `missing`(없음) 또는 `damaged`(손상)가 나옵니다. 권한 거부 등 다른 읽기 오류나 `status.json` 손상은 목록 조회가 `ioError`로 실패하며 오류 문구에 대상 파일이 나옵니다.

회로 스냅샷에서 소자를 확인할 수 있으면 `channels` 항목에 `partPath`도 반환합니다. 예를 들어 전류 채널 `X1/L1_A`의 기록 소자는 `X1/L1`입니다. `waveInfo`로 독립 파형 파일을 열면 파일에 기록된 채널 이름과 단위를 반환합니다.

`runs`의 각 항목과 `status` 응답에는 조회 시점에 실행 폴더에 있는 파일 크기의 합계 `sizeBytes`(바이트)가 들어갑니다. 진행 중에는 파형이 기록되면서 값이 커질 수 있습니다.

```powershell
& {
    Invoke-LitzSim runs $probe.DirectoryName
    Invoke-LitzSim measure $run.runDirectory --channel VC_V --channel VP1_V --from 0.0002 --to 0.0008
}
```

`measure`는 파형 파일 또는 기록된 파형이 있는 백그라운드 실행 폴더를 받습니다. 두 커서 시각 `from`, `to`(초, 순서 무관)를 받아 신호별로 다음을 반환합니다.

- 각 시각에 가장 가까운 원본 행(`from`, `to`의 `row`, `t_s`, `value`)과 그 차이 `delta`(`to.value − from.value`). 같은 거리면 앞 행입니다.
- 두 시각 사이 구간에서 원본 행을 직선으로 이은 파형의 평균 `average`, RMS `rms`, 최솟값 `minimum`, 최댓값 `maximum`.
- 응답 머리의 `deltaTime_s`(`to − from`)와 `frequency_Hz`(1/|`to − from`|, 두 시각이 같으면 `null`).

구간 양 끝은 앞뒤 원본 행 사이를 선형 보간하고, 결과 시간 범위 밖은 잘라 냅니다. 구간이 결과 밖이면 통계는 `null`입니다. 같은 시각 [두 행](cli.md#파형-기록)(불연속)은 잇지 않습니다.

- 구간은 시작 시각에서 오른쪽 극한, 끝 시각에서 왼쪽 극한을 씁니다.
- 두 행 사이는 폭이 0이라 적분에 더하지 않고, 최소·최대에는 두 값을 모두 넣습니다. 커패시터와 전압원만으로 닫힌 고리가 있는 회로에서는 스위치나 다이오드가 켜지는 시각의 오른쪽 행과 바로 이어지는 행에 실제보다 큰 전류가 기록될 수 있습니다. [파형 기록](cli.md#파형-기록)을 참고합니다.
- 커서가 정확히 에지 시각이면 왼쪽 극한 행을, 에지 뒤면 오른쪽 극한 행을 가장 가까운 행으로 고릅니다. 두 시각이 같은 구간의 통계도 왼쪽 극한입니다.

`status.json`은 `running`, `stopping`, `completed`, `canceled`, `failed`와 함께 접수 시각 `startedAt`(Unix ms)과 실행한 회로 파일 이름 `circuit`을 기록합니다. `status`와 `stop`은 현재 상태, `simulatedTime`, 조회할 수 있는 파형의 끝 시각 `writtenTime`(게시된 행이 없거나 실행이 실패했으면 생략), `stopTime`(초), 기록 시작 설정 `outputStart`(초, 기본값 0), `warnings` 배열, 실패 시 `error`를 반환합니다. 실행을 맡은 상주 코어의 연결이 먼저 끊겨 취소된 실행에는 `ownerClosed: true`가 있고, `stop`으로 중지한 실행에는 없습니다.

해석기는 시작 후 10 ms부터 첫 파형 묶음의 기록을 요청하고, 25 ms부터 첫 진행률을 게시합니다. 이후 파형 기록 요청 간격은 150 ms, 진행률 게시 간격은 100 ms입니다. `status`에서 `writtenTime`이 보이면 그 시각까지 `wave`로 조회할 수 있습니다. 짧은 회로에서는 첫 조회 때 이미 완료된 파형을 받을 수 있습니다.

`stop`의 접수 응답은 `stopping`과 그 시점의 `writtenTime`을 반환합니다. 해석 프로세스가 종료되면 그 시각까지의 완전한 행만 `result.litzwave`로 확정하고 상태를 `canceled`로 게시합니다. 이후 `status`와 다시 호출한 `stop`에서도 같은 `writtenTime`을 반환합니다. 첫 기록 전에 중지하면 결과 파일을 만들지 않습니다. 실행 중 첫 행 묶음이 게시되기 전에는 `waveformNotReady`를 반환합니다. 파형을 남기지 않은 중지 실행이나 실패한 실행을 조회하면 `runNotCompleted`를 반환합니다.

일반 실행의 `status.json`과 `status`, `runs` 응답에서 `build.version`은 해석 엔진 버전이고 `build.sha256`은 해석에 사용한 실행 파일의 SHA-256입니다. 해석 프로세스가 해시를 기록하기 전이거나 해시를 구하지 못한 경우와 이전 기록에서는 `build`가 생략됩니다.

`recording`은 파형의 기록 방식입니다. `convention`이 `leftRight`이면 같은 시각의 두 행이 [왼쪽 값과 오른쪽 값](cli.md#파형-기록)입니다. `keptChannels`에는 [두 값을 따로 구하지 못해](cli.md#파형-기록) 이전 방식의 값을 한 번이라도 저장한 채널이 들어갑니다. 빈 배열이면 그런 채널이 없는 실행입니다. `recording` 자체가 없으면 파형이 없거나 이 항목을 남기지 않던 버전의 실행이라 기록 방식을 알 수 없습니다. 그런 실행에서는 제어 신호의 왼쪽 행이 바로 앞 계산의 값일 수 있으니, 새 실행과 비교하려면 다시 실행하세요. 실행 중이거나 중지한 실행에서는 `writtenTime`까지를, 분기한 실행에서는 공통 구간까지 포함해 셉니다.

`integrationStep.requested_s`는 요청한 해석 간격이고 `integrationStep.applied_s`는 실제 적용 간격입니다(초). 완료 상태의 `warnings`와 적용 간격은 같은 회로를 `run`했을 때의 값과 같습니다. 진행 중이거나 실패·취소된 실행에는 접수 시점에 계산한 경고와 해석 간격, 그때까지 알린 `comparatorChatter`가 남습니다.

첫 해에서 구동을 잠시 끈 영향은 `temporaryDrive`, 첫 표본에 남은 저장 상태 충돌은 `firstSampleConflict`로 알립니다. [첫 전기 해의 경고](cli.md#첫-전기-해의-경고)에서 표본 시각과 관련 소자를 확인하는 방법을 설명합니다.

[곱셈·나눗셈 블록](control.md#곱셈나눗셈)의 `/` 입력이나 수식 블록에서 수락된 해석 스텝에 0으로 나누면 `warnings`에 `divisionByZero`가 블록마다 한 번씩 기록됩니다. `partIds`에는 블록 ID가, `message`에는 처음 발생한 시각(초)과 적용한 처리 방식이 표시됩니다.

비교기 하나가 적용 해석 간격 하나에서 5,000번 이상 전환하면 `warnings`에 `comparatorChatter`가 비교기마다 한 번씩 기록됩니다. 실행 중에도 `status`에서 볼 수 있습니다. `partIds`에는 비교기 ID가, `message`에는 5,000번째 전환 시각(초)이 표시됩니다. 서브회로 안의 비교기는 `X1/CMP`처럼 경로로 적습니다. 해석은 멈추지 않고 결과도 바뀌지 않지만, 실행이 매우 느려지고 파형 파일이 커집니다. 다음을 확인하세요.

- **변조 신호의 크기**: 전류 제어기의 출력을 DC 전압으로 나누지 않은 것처럼, 변조 신호가 캐리어보다 훨씬 크거나 빠르게 변하는지 확인합니다.
- **샘플링**: 측정값이 비교기에 바로 닿으면 [샘플러](control.md#샘플링과-갱신-시점)를 넣어 스위칭 주기마다 한 번 읽습니다.
- **히스테리시스**: 측정값을 기준과 직접 비교한다면 켜는 값과 끄는 값에 차이를 둡니다.

`limits`에는 한계에 걸린 제어 블록이 담깁니다. `status`와 `runs`에서 완료되거나 중지된 실행을 조회하거나 `run`으로 해석하면 볼 수 있습니다. `limits.blocks`가 빈 배열이면 걸린 블록이 없는 실행이고, `limits` 자체가 없으면 기록이 없는 실행입니다. 진행 중이거나 실패한 실행과 이 기록을 남기지 않던 버전의 실행이 여기에 해당합니다.

| 항목 | 뜻 |
| --- | --- |
| `end_s` | 한계를 확인한 마지막 시각. 중지한 실행은 해석을 멈춘 시각이라 `writtenTime`보다 늦을 수 있음 |
| `blocks[].partId` | 블록 ID. 서브회로 안이면 `X1/PI1`처럼 사용처 경로 |
| `blocks[].quantity` | `output`은 PI 출력 또는 적분값, `duty`는 PWM이 읽은 듀티 지령, `frequency`는 위상천이 PWM이 읽은 주파수 지령 |
| `blocks[].min`, `max` | 이 실행에 적용한 한계. 제한이 없는 쪽은 생략 |
| `blocks[].count`, `first_s`, `last_s` | 걸린 횟수와 처음 걸린 시각, 마지막으로 풀린 시각 |
| `blocks[].above_s`, `below_s` | 상한과 하한에서 걸린 시간의 합 |
| `blocks[].untilEnd` | 실행 끝까지 이어진 마지막 구간의 시작 시각 `from_s`와 그 안의 횟수 `count`. 끝나기 전에 풀렸으면 생략 |
| `blocks[].timelinePercent` | 설정한 전체 해석 시간을 48등분한 칸마다 걸린 시간의 비율(%) |

확정된 제어 갱신의 값이 잘렸으면 다음 갱신까지를 걸린 시간으로 셉니다. 한계와 같은 값은 세지 않습니다. PWM은 주기 시작에 읽은 지령으로 그 주기 전체를 판단합니다. **순환** 적분기와 리미터는 기록하지 않습니다. 기록 시작 시각을 늦춘 실행도 0초부터 확인하므로 파형에 없는 구간에서 걸린 것도 나옵니다.

풀린 시간이 다음 허용 간격보다 길지 않으면 걸린 구간이 이어진 것으로 보고 `untilEnd`를 정합니다.

- 블록의 값이 신호로 이어지는 PWM과 캐리어 비교기 가운데 가장 느린 것의 두 주기입니다. PWM은 자기 두 주기를, 위상천이 PWM은 최소 주파수의 두 주기를 씁니다. 전력단을 거친 연결은 보지 않습니다.
- 이어지는 PWM이 없거나 주기가 해석 간격보다 짧으면 적용 해석 간격의 두 배입니다.
- 설정한 해석 시간의 5%를 넘지 않습니다. 중지한 실행의 끝은 멈춘 시각의 5%로도 확인합니다. 두 주기가 실행의 큰 부분을 차지하면 잠깐 걸린 것도 끝까지로 읽히기 때문입니다. 그래서 스위칭 40주기보다 짧은 실행에서는 허용 간격이 두 주기보다 짧습니다.

파형 응답은 요청 범위 `timeRange`, 지금까지 쓰인 구간의 끝 시각 `writtenTime`(초), 완료 여부 `complete`(완료된 실행이나 직접 연 파형 파일이면 `true`, 진행 중이거나 중지된 실행 폴더면 `false`)와 채널별 `name`, `unit`, `minimum`, `maximum`, `points`를 반환합니다. `measure` 응답에도 `writtenTime`과 `complete`가 함께 들어갑니다. 실행 중 읽기에서는 `status.json`에 게시된 `writtenTime` 이하의 완전한 행만 읽어 파일 끝의 쓰다 만 행이나 같은 시각 두 행 중 한쪽만 노출하지 않습니다. 각 점의 `row`는 파일의 0부터 시작하는 행 번호이며 `t_s`와 `value`는 원본값입니다. 조회는 양 끝 시각을 포함합니다. 첫 행과 마지막 행, 픽셀 구간별 최솟값·최댓값의 행, 양옆과 값이 다른 피크의 인접 행을 조회 범위 안에서 시간순으로 반환합니다. 같은 시각 두 행에 걸친 피크는 두 행 앞뒤의 행과 비교합니다. 범위에 행이 없으면 극값은 `null`, 점은 빈 배열입니다.

첫 조회에서는 공개된 행을 작은 묶음으로 나눠 읽으며 시각 순서와 모든 신호의 값을 검사합니다. 파일이 클수록 첫 조회에 시간이 더 걸립니다. 상주 모드는 파형 하나의 시간 범위와 신호별 극값을 블록 단위로 기억하고, 조회나 측정에 필요한 원본 행을 파일에서 읽습니다. 이 색인과 미리 계산한 전체 구간 통계에는 합계 96 MiB까지 씁니다.

실행 중에는 새로 게시한 행을 색인에 추가합니다. AC 스윕이 같은 측정점을 다시 계산하면 새 시도의 파형으로 색인을 다시 만듭니다. 완료되거나 중지되면 최종 `result.litzwave`를 읽습니다. 확정된 파일은 조회마다 크기와 수정 시각을 확인해 바뀌었으면 다시 읽습니다.

### 실행마다 바꾼 값

**앞 실행에서 바꾼 값**에는 두 간격의 수식 변경이 **해석 간격**과 **저장 간격**으로 표시됩니다. 해석 간격을 수식으로 정하면 파형 하단의 요청값 옆에 실행 당시의 수식이 표시됩니다. 실제로 계산에 쓴 간격은 적용값에서 확인합니다.

`runs FILE`의 각 항목에는 앞 실행과 무엇이 다른지 `previous`가 붙습니다. 두 실행 폴더의 회로 스냅샷을 현재 형식으로 올린 뒤 비교하므로 형식 버전만 다르면 차이로 나오지 않습니다. 소자 위치와 배선 모양도 제외합니다. 비교 대상은 `simulationRevision`과 같습니다.

| `previous.relation` | 뜻 |
| --- | --- |
| `first` | 이 회로 파일의 첫 실행 |
| `immediate` | `runId`가 바로 앞 실행 |
| `remaining` | 앞 실행을 기록하지 않던 버전의 실행이라, 남아 있는 앞 기록 `runId`와 비교함. 그 사이 실행이 정리됐을 수 있음 |
| `unknown` | 비교할 앞 기록이 없음 |

- `changes`는 바뀐 항목의 배열입니다. 종류 `kind`와 소자 `id`, 변수·정의·[시계 입력](file-format.md#서브회로-경계를-넘는-샘플링) 이름 `name`, 항목 `key`, 이전 값 `from`, 새 값 `to`로 나타냅니다. 서브회로 정의 안의 변경에는 정의 이름 `in`이 붙습니다. 배선은 `wiring` 한 항목입니다. 바뀐 것이 없으면 빈 배열입니다.
- 비교할 수 없으면 `changes` 대신 이유 `unavailable`이 나옵니다. `removed`는 앞 실행이 정리되거나 삭제된 경우, `snapshot`과 `previousSnapshot`은 그 실행 또는 앞 실행의 스냅샷을 읽을 수 없거나 `status.json`의 `revision`과 맞지 않는 경우입니다. 이전 형식의 스냅샷은 변환하기 전 파일의 해시로 확인합니다. 나머지 실행은 그대로 비교합니다.
- 스윕·AC 스윕·계단 응답 실행에는 `case`에 종류 `kind`와 적용한 `operations`가 함께 나옵니다. 서브회로 정의 안의 값이면 연산마다 정의 이름 `in`이 붙습니다. 조건이 하나인 `batch` 실행에는 원본 회로의 해석 revision `baseSimulationRevision`도 있습니다. `case.json`의 형식이 맞지 않으면 `case`만 생략합니다.

`runs FILE --current`는 저장된 회로와 비교해 `runs.<runId>.changes`(실행 값 `from` → 지금 값 `to`)를 반환합니다. 폴더를 주는 `runs DIR`은 비교하지 않습니다.

`name RUN_DIR "이름"`으로 실행에 100자 이하의 한 줄 이름을 붙이고, `name RUN_DIR ""`로 지웁니다. 이름은 실행 폴더의 `label.json`에 저장되며 `runs` 응답의 `name`에 나옵니다. 이름이 있는 실행은 고정한 실행처럼 [자동 정리](#실행-보관과-정리)에서 빠지고, 이름을 지우면 다시 정리 대상이 됩니다.

## 주파수 성분과 두 신호의 비

위 `buck-probe.litzsim` 실행이 완료되면 0~1 ms에 들어 있는 10 kHz 성분을 다음과 같이 읽습니다. 두 채널을 지정하면 **두 번째 채널을 첫 번째 채널로 나눈 비**도 받습니다. 이 예제의 비는 `VC_V / VP1_V`입니다.

```powershell
& $cli measure $run.runDirectory --channel VP1_V --channel VC_V --from 0 --to 0.001 --frequency-hz 10000
```

- `--frequency-hz`에는 양의 주파수(Hz)를 지정합니다. 응답의 `fundamentalFrequency_Hz`는 요청한 10,000 Hz이고, 기존 `frequency_Hz`는 커서 간격의 역수인 1,000 Hz입니다.
- 각 채널의 `fundamental`은 실수부 `re`와 허수부 `im`을 담습니다. 구간 길이 T에 대해 원본 행을 직선으로 이은 파형을 `(2/T) ∫ x(t) exp(−j2πft) dt`로 적분합니다. 위상 기준은 파형의 0초입니다. 직류 성분이 섞이지 않도록 측정 주파수의 **정수 주기**를 사용합니다. 주기 수는 자동으로 맞추지 않습니다.
- 채널이 두 개일 때 `ratio.gain_dB`는 비 H의 `20 log₁₀|H|`, `ratio.phase_deg`는 (−180°, 180°] 범위의 위상입니다. 위 예제는 약 −3.983 dB, 159.77°입니다. 기동 구간을 포함한 두 파형의 성분 비입니다.
- 분모 성분이 0이면 `ratio.status`는 `noReference`, 분모가 있고 분자 성분이 0이면 `noResponse`입니다. 두 경우 모두 이득과 위상은 `null`입니다. 직류 적분에서 남는 반올림 오차를 줄이기 위해 성분 크기가 구간 내 신호 절댓값 최댓값의 약 7.1 × 10⁻¹⁵배 이하이면 0으로 처리합니다.
- 구간 전체가 기록되지 않았거나 두 시각이 같으면 `fundamental`은 `null`, `fundamentalReason`은 `incompleteWindow`입니다. 두 채널의 비도 같은 사유로 이득과 위상이 비어 있습니다. 평균과 RMS 등은 기존과 같이 기록된 구간에서 구합니다.

## 일괄 실행의 조건 기록

함께 보기 · [조건별 실행 폴더에서 해석 간격과 파형 비교하기](compare-runs.md)

[batch](cli.md#운전점-일괄-실행)로 접수한 조건마다 `runs/<회로 이름>/<runId>/`에 후보 회로 `circuit.litzsim`과 `status.json`, `case.json`이 생깁니다. 완료한 파형 `result.litzwave`는 행의 `runDirectory`를 `measure`나 `wave`에 넘겨 조회합니다. `status.json`의 `revision`과 `simulationRevision`은 후보 기준입니다.

`case.json`에는 원본 문서의 `baseRevision`, 조건의 `caseId`, 한 번에 요청한 조건 수 `caseCount`, 원본의 해석 revision `baseSimulationRevision`, 해석 설정을 포함한 편집 연산 `operations`, 대상별 계산값 `applied`, 펼친 회로의 소자 경로별 숫자 파라미터 `resolvedParameters`가 있습니다. 정의 내부 연산에는 `in`으로 정의 이름이 표시됩니다. `caseCount`와 `baseSimulationRevision`은 이 값을 남기지 않던 이전 버전의 기록과 상주 요청 `batchStart`(화면의 파라미터 스윕)의 기록에는 없습니다.

[`commonUntil_s`로 분기한 실행](cli.md#공통-구간-뒤-분기-실행)에는 원본 사본 `base.litzsim`도 있습니다. `case.json`의 `before`는 변경 전 축 값, `commonUntil_s`는 분기 시각, `build`는 실행 파일의 버전과 SHA-256입니다. `replay`에는 기울기를 제외한 한 행짜리 목록이 있습니다. 같은 빌드에서 이 목록을 JSON 파일로 저장하고 `litzsim batch base.litzsim --cases replay.json --expect REV`로 처음부터 재실행합니다. `REV`에는 `baseRevision`을 넣습니다. 후보 `circuit.litzsim`만 실행하면 처음부터 변경된 저항값을 씁니다.

공통 구간에서는 진행 시각과 `comparatorChatter` 경고만 갱신합니다. 이 경고는 모든 갈래에 남습니다. 분기 후 각 갈래의 기록기에 앞 구간을 복사하고, 같은 시각의 행이 확정된 구간부터 파형을 게시합니다. `stop`은 지정한 행만 중지하고 `batchStop`은 목록 전체를 중지합니다.

화면이나 `serve`에서 공통 구간을 계산하는 동안 실행 중인 행을 모두 중지하면, 접수를 기다리는 행 중 후보 검사를 통과하는 행이 있을 때만 공통 계산을 계속합니다. 예를 들어 저항을 500 Ω, 0 Ω 순서로 바꾸는 두 행에서 첫 행을 중지하면 둘째 행은 저항값 오류로 실행할 수 없어 분기 시각까지 기다리지 않고 일괄 실행이 끝납니다.

같은 일괄 실행 안에서는 여러 조건을 동시에 해석합니다. 목록을 처리하는 동안 같은 회로 파일의 `start`나 다른 일괄 실행의 접수는 `runInProgress`로 거절됩니다. 반대로 `start`가 진행 중이면 일괄 실행의 접수 단계에서 각 행에 `runInProgress`가 표시됩니다.

실행 중이거나 측정이 끝나지 않은 조건의 폴더는 자동 정리하지 않습니다. 일시적으로 보관 한도를 넘으면 측정이 끝날 때 다시 정리합니다. 먼저 접수한 조건의 폴더가 정리돼도 결과 표에 `runId`와 측정값은 남고 `runDirectory: null`, `runDirectoryReason: "pruned"`가 표시됩니다. 표를 받은 뒤에도 다음 실행에서 폴더가 정리될 수 있습니다. 계속 보관할 실행은 `pin`으로 고정하거나 `name`으로 이름을 붙입니다.

## 계단 응답 실행

`litzsim serve`의 한 연결에서 [계단 응답](cli.md#계단-응답)을 실행합니다. 고정 주파수 PWM 하나를 쓰는 회로에서 상수·계단 지령이나 저항 부하를 바꿉니다. 계단 지령이면 루프의 `heldReference`가 부하 시험에서 유지할 값입니다. 후보 제외 사유와 실행 거절은 `reason`으로 구분할 수 있습니다.

1. `stepResponsePreview`에 작업본 `document`를 보내 후보와 `revision`을 받습니다.
2. `stepResponseStart`에 같은 `document`, 저장 파일 경로 `file`, `expectedRevision`을 보냅니다. 선택 사항인 `settings`는 CLI 요청 파일과 같은 객체입니다. 응답의 `stepId`로 조회합니다.
3. `stepResponseStatus`에 `stepId`를 보냅니다. 실행 중인 각 행에 `simulatedTime`, `stopTime`(초), `stage`(`warmup` 또는 `observation`)가 있습니다. `stepResponseStop`에도 같은 ID를 보냅니다. `done: true` 응답은 한 번만 받으며 조회 성공은 `ok`, 실행 성공은 `stepOk`입니다.

적용 전에 보상기 편집만 검사할 때는 `stepTuningPreview`에 `document`, `expectedRevision`과 `settings`를 보냅니다. `settings`에는 `sum`, `blockId`, `compareOps`와 필요한 경우 정의 이름 `in`을 넣습니다. 비교 사본과 같은 편집 검사를 거쳐 `draftRevision`, `draftTargets`, `ops`, `in`을 받습니다. 이 요청은 실행 기록을 만들지 않습니다.

`rows`는 `before`, `after` 순입니다. 실패·중지된 행에는 지표가 없고 완료한 행은 유지됩니다. 계단 직전 20주기 중 하나라도 허용대를 벗어나면 비교를 보류합니다(`comparisonReady: false`). 직전 또는 마지막 20주기 평균이 모두 허용대의 같은 쪽 밖에 있고 변동 폭이 허용 반폭의 10% 이내이면 입력 전압과 출력 제한에서 지령에 도달할 수 있는지, 표본 시점은 적절한지 확인하라는 안내가 나옵니다. PWM 한 시점의 표본은 목표를 따라도 주기 평균은 다를 수 있습니다. 이 안내는 정착 판정을 바꾸지 않습니다.

요청에 `"averages":true`를 넣으면 직전 20주기의 `preAverages`와 계단 이후의 `averages`를 받습니다. 계단을 0초로 놓고 주기 번호를 각각 −20과 0부터 세면 점의 시각은 `(번호 + 0.5) × period_s`입니다. `rawRange`는 마지막 주기의 원파형 최솟값과 최댓값입니다.

실행별 `case.json`에 원본 리비전, 계단 조건, 편집 연산, 빌드가 남습니다. 같은 연결에서 파일별로 최근 완료한 조정 전 결과를 기억합니다. 해석 리비전, 사본의 해석 조건, 빌드, 계단과 채널·관찰 구간·허용대가 같은 비교에서는 조정 후만 실행합니다(`reused: true`). 파형이 정리되면 `runId`와 집계값은 남고 `runDirectory`는 `null`입니다.

## 응답 지도 실행

`serve`와 플러그인 Host는 다음 요청 이름과 필드를 공유합니다. [CLI 응답 지도](cli.md#pi-응답-지도)와 같은 연산을 실행합니다.

1. `tuningMapCheck`에 작업본 `document`와 `blockId`를 보내 `revision`과 `selection`을 받습니다.
2. `tuningMapStart`에 같은 두 필드, 저장 경로 `file`, `expectedRevision`을 보냅니다. `settings`는 CLI의 요청 객체이며 생략할 수 있습니다. 요청으로 알 수 있는 스윕·계단 설정 오류는 접수 전에 반환합니다. 안쪽 루프의 실제 동작점이 필요한 조건은 동작점 측정 직후 다시 검사합니다. 접수 응답의 문자열 `mapId`는 이번 실행을 가리킵니다.
3. `tuningMapStatus`에 `mapId`를 보냅니다. `stage`는 준비(`preparing`), 조정 전(`baseline`), 측정(`sweep`), 후보(`cells`), 종료(`done`) 순입니다. 스윕은 `pointsCompleted`와 `pointsTotal`, 후보는 `cells.completed`와 `cells.total`로 진행을 봅니다. `cells.unavailable`은 목표를 풀지 못한 칸 수입니다.
4. `tuningMapStop`에 같은 ID를 보내고 `done: true`까지 조회합니다. 최종 응답은 한 번만 받습니다. 완료한 행은 유지되고 중지한 행은 `canceled`, 시작하지 않은 행은 `notRun`입니다. 조회 성공은 `ok`, 지도 실행 성공은 `mapOk`입니다. `sweepId`는 다음 확대에 사용합니다.

`before`는 조정 전 응답입니다. `basis: "sample"`은 각 PWM 주기에 PI가 마지막으로 읽은 피드백 값을 출력 단위로 환산해 `preSamples`와 `samples`에 넣습니다. 같은 시각에 표본과 PI가 갱신되면 새 값을 쓰고, PI 갱신이 없는 주기는 직전에 읽은 값을 유지합니다. 예를 들어 PI가 주기 시작에 갱신되고 전류는 켜짐 가운데에 표본화되면 직전 주기의 가운데 표본을 씁니다. PI가 샘플러의 가운데 시계를 상속하면 그 주기의 가운데 표본을 씁니다. 정착·오버슈트·피크는 모두 같은 열에서 구합니다. 샘플러가 없으면 `basis: "average"`로 [계단 응답](#계단-응답-실행)과 같은 주기 평균을 씁니다. 시간은 주기 단위이며 `peak_s`는 피크가 나온 주기의 중심입니다.

- 직전 20주기가 모두 허용대에 있어야 칸의 `comparisonReady`가 참입니다. 관찰 끝까지 연속 10주기 이상 허용대에 머문 마지막 구간의 시작이 `settled_s`입니다. 미정착이면 `null`입니다. 지령 상승 시 `overRatio`에 100을 곱하면 오버슈트 백분율입니다. 부하 변경은 `under`와 `over`를 출력 단위로 봅니다.
- `preAverages`, `averages`와 마지막 원파형 범위 `rawRange`는 항상 실제 출력 기준입니다. 표본을 쓰면 `meanMetrics`에서 평균 기준 지표와 경고도 확인합니다. `meanOutsideBand`는 제어기 표본이 허용대에 들어와도 평균이 벗어날 수 있다는 안내입니다.
- 지도용 주입 사본은 보드선도와 분리해 `runs/<회로 이름>/map-sweeps/`에 최근 스윕 10개를 저장합니다. 같은 원본·PI의 완료된 측정을 다시 쓸 때 빌드와 계단 조건도 같으면 `before.reused`가 참입니다. 안쪽 PI는 동작점을 다시 확인합니다. 조정 전 응답과 각 칸의 `runId`와 `runDirectory`는 `null`입니다. 다시 그릴 때는 최종 응답의 지표와 주기 평균·표본 열을 사용하세요. 저장한 스윕은 확대에 쓰며 지도 전체를 저장하지는 않습니다.

## AC 스윕 요약

[AC 스윕](cli.md#ac-스윕)의 표는 회로 파일 옆 `runs/<회로 이름>/sweeps/<sweepId>.json`에 저장됩니다. `runs FILE --sweeps`는 최근 순으로 ID를 나열합니다. `runs FILE --sweep ID`로 읽은 `sweep`에는 표준 출력과 같은 원본 `baseRevision`·`simulationRevision`, 설정, 피크와 선택 근거, 점별 결과와 실행 ID, 교차와 여유가 있습니다. 이후 정리된 파형은 조회 시 `runDirectory: null`, `runDirectoryReason: "pruned"`로 표시합니다.

```powershell
$file = "examples/buck-ac-sweep.litzsim"
$ids = (& $cli runs $file --sweeps | ConvertFrom-Json).sweeps
$saved = (& $cli runs $file --sweep $ids[0] | ConvertFrom-Json).sweep
$saved.summary
$saved.rows[0]
```

[대상을 골라 실행한 스윕](cli.md#한-번-측정하고-응답-바꾸기)은 `target`과 `selection.site`에 요청과 교란 위치를, 안쪽 PI는 `selection.heldCommand`, `heldChannel`과 `operatingPoint.value`에 고정 위치와 채널, 값을 남깁니다. 측정한 행의 `spectrum.signals`에는 채널마다 전체 기본파 `full`과 짝수 주기의 앞뒤 기본파 `halves`가 복소 성분(`re`, `im`)으로 남습니다. `residualRms`는 잔차 실효값입니다. `spectrum.clipped`는 한계에 닿은 경로 채널 목록, `sparse`는 반주기 이상 기록 공백 여부입니다. 예전 요약과 `--inject`로 측정한 한 쌍은 그대로 열립니다. 신호별 기본파가 없는 요약에서 응답 전환을 요청하면 `responseUnavailable`을 반환합니다.

측정 행의 `sampleAt`은 지령을 읽는 대상 단자입니다. 해당 지령이나 같은 선의 프로브를 기준이나 출력으로 고른 쌍은 `warnings`에 `continuousCommand`가 있으면 연속값으로, 없으면 유지값으로 구한 기본파와 잔차를 씁니다. 예를 들어 오차 합산기와 안쪽 PI 사이에 리미터나 샘플러가 있으면 바깥 지령은 `sampleAt`이 있어도 연속값으로 저장됩니다. 원파형에는 연속 신호가 남습니다. [응답을 바꿀 때](cli.md#한-번-측정하고-응답-바꾸기)도 저장한 성분을 그대로 쓰므로 이전에 연속값으로 잰 조작량을 고르면 `continuousCommand` 경고가 유지됩니다.

스윕 저장 파일의 `measuredDocument`에는 측정 창에 맞춰 바꾸기 전의 원본 회로를 보관합니다. 상주 모드에서는 측정을 시작한 작업본입니다. `ac-sweep` 출력, `acSweepStatus`와 `runs` 조회 응답에는 이 필드가 없습니다. 보상기 요청은 저장 파일에서 원본을 직접 읽습니다. 파형이 정리되거나 프로그램을 다시 연 뒤에도 이 원본과 측정점에서 [보상기 조정](cli.md#보상기-조정)을 이어갈 수 있습니다. 선택한 보상기 값만 달라졌거나 도면만 편집한 경우에 가능합니다. 부하 등 다른 실행 입력이 바뀌면 `circuitChanged`의 `paths`를 확인하고 다시 측정하세요. 원본이 없는 이전 요약도 열 수 있으며 현재 `simulationRevision`이 같을 때만 조정할 수 있습니다.

피크가 정해진 뒤 `.jsonl`의 첫 줄을 끝까지 쓰면 목록에 ID가 나타납니다. 첫 줄을 쓰는 중이거나 쓰다가 중단된 기록을 ID로 직접 조회하면 `state`는 `incomplete`, `rows`는 빈 배열입니다. 피크를 정하기 전에 중단하면 요약이 없습니다.

각 행이 끝날 때마다 `.jsonl`에 추가하고, 종료할 때 최종 JSON으로 바꿉니다. 모든 점이 완료되면 `state`는 `completed`, 하나라도 실패하면 `failed`입니다. 조회 성공 여부는 바깥 `ok`, 스윕 성공 여부는 `sweep.ok`입니다. Ctrl+C로 중단되면 같은 조회 명령으로 마지막까지 온전히 기록한 행을 읽습니다. 이때 `state`는 `incomplete`이고 결과가 없는 점은 `notRun`입니다.

스윕을 시작하고 마칠 때 같은 회로 파일의 요약을 최근 10개까지 남깁니다. 중단된 요약도 개수에 포함합니다. 점별 실행의 보관 한도와 고정 여부는 요약에 영향을 주지 않습니다.

### 고정 위치의 표본 리플 기록

리플 안내가 있는 단일 귀환 경로에서 센서 → 주입 → 샘플러 → 상수 지령과의 합산 → PI → 듀티 PWM이 이어지고, 샘플러가 그 PWM의 고정 위치를 매 주기 한 번 읽으며 PI도 같은 주기로 동작하면 측정 행에 `sampledFeedback`이 추가됩니다. 이때 샘플러의 유지 출력도 점별 파형에 기록합니다. 측정한 루프 이득과 정착 재시도의 기준은 그대로입니다. 이 정보는 스윕 결과에만 저장하며 회로 파일 버전은 바뀌지 않습니다.

| 필드 | 의미 |
| --- | --- |
| `sampler`, `pi`, `pwm`, `period_s`, `position` | 펼친 블록 ID와 표본 주기(초), PWM 주기 내 고정 위치 |
| `reference`, `output` | 원래 루프의 주입 직후 U와 직전 Y의 채널 이름. 측정 이득은 −Y/U입니다. |
| `q.re`, `q.im` | 같은 창에서 유지 출력 W와 U의 기본파 비를 영차 유지 응답으로 나눈 복소수 Q의 실수부와 허수부. 주파수 f, 주기 T, h=πfT에서 유지 응답은 exp(−jh) sin(h)/h입니다. |
| `halfWindowDelta` | 앞뒤 반창의 W/U 이득 차와 위상 차의 절댓값을 d dB와 a 라디안으로 쓸 때, Q의 크기에 10^(d/20) exp(ja)와 1 사이의 거리를 곱한 추정치 |
| `valid`, `reason` | 측정 당시 사용 가능 여부와 불가 사유. 기본파나 반창을 얻지 못하면 해당 수치가 빠질 수 있습니다. 측정 주기가 홀수이면 반창이 없어 보정할 수 없습니다. |

옛 결과와 지원하지 않는 경로에는 이 필드가 없습니다. 원본 루프 쌍을 다른 응답으로 바꿔 보더라도 보상기 조정에는 원래 루프 자료를 사용합니다. [보정과 보류 조건](cli.md#보상기-조정)을 확인하세요.

### 상주 모드에서 AC 스윕 실행하기

`litzsim serve`의 한 연결에서 JSON을 한 줄씩 보냅니다. `acSweepPreview`와 `acSweepStart`는 저장 전 작업본 `document`와 같은 `settings`를 사용합니다.

| 요청 `op` | 입력과 응답 |
| --- | --- |
| `acSweepPreview` | `document`만 보내면 해석 없이 `revision`, 주입 후보 `candidates`, 채널별 단위 `channels`를 받습니다. 후보는 경로별로 선택 가능하면 `null`, 블록이나 상위 사용처가 비활성이면 `"disabled"`입니다. 예를 들어 `{"X1/INJ":null}`입니다. 후보가 없으면 빈 객체입니다. |
| `acSweepStart` | `document`, 저장한 회로의 `file`, 미리보기의 `revision`을 넣은 `expectedRevision`, `settings`를 보냅니다. 작업본과 설정을 고정하고 문자열 `sweepId`를 반환합니다. 리비전이 다르면 `revisionConflict`, 같은 회로가 실행 중이면 `runInProgress`입니다. |
| `acSweepStatus` | 같은 연결에서 `sweepId`를 보냅니다. `done: true`인 마지막 응답은 한 번만 받습니다. 조회 성공은 `ok`, 스윕 성공은 `sweepOk`입니다. |
| `acSweepStop` | `sweepId`를 보냅니다. `ok: true`는 중지 요청을 접수했다는 뜻입니다. 종료까지 `acSweepStatus`로 확인합니다. 입력 연결을 닫아도 기동과 진행 중인 점을 중지하고 다음 점을 시작하지 않습니다. |

`settings` 예시는 `{"blockId":"INJ","mode":"loop","perDecade":20}`입니다. `mode`는 기본 `loop` 또는 `transfer`입니다. 전송비는 `output`을 지정하고 필요하면 `input`도 지정합니다. 입력의 기본값은 주입 직후 신호입니다. `from_Hz`, `to_Hz`, `perDecade`, `peak`, `warmup_s`, `minSettle_s`, `settleCycles`, `cycles`, `jobs`는 [명령행 선택지](cli.md#ac-스윕)와 단위와 기본값이 같습니다. `minSettle_s`를 생략하면 자동 재측정하며 0을 주면 한 번만 측정합니다.

`acSweepPreview`와 `acSweepStart`에서 자리를 고르려면 `settings.blockId`와 `mode` 대신 `settings.target`에 [acTarget의 대상](cli.md#ac-스윕-대상과-실행-사본)을 넣습니다. 예를 들어 `{"target":{"blockId":"PI"},"from_Hz":100,"to_Hz":400,"points":3}`입니다. `points`는 양 끝을 포함한 총점 수이며 `perDecade`와 함께 쓸 수 없습니다. 미리보기의 `selection`에서 위치와 식을 확인하세요. 고정 지령의 운전점 측정은 시작 요청 후 진행합니다.

```jsonl
{"op":"acResponse","file":"buck.litzsim","sweepId":"…","pair":{"output":"L1_A","reference":"PI_out","sign":1}}
```

`acResponse`는 저장된 ID로 조회합니다. `pair.sign`은 생략할 수 있습니다. `ok`는 조회 성공, `sweep.ok`는 해당 쌍의 측정 성공입니다. `sweep.selection.selected`에 적용한 식, `rows`에 이득·위상·경고, `gainCrossings`, `phaseCrossings`, `summary`에 교차와 여유가 나옵니다. 원파형을 정리해도 조회할 수 있습니다. 조회 결과에는 신호별 `spectrum`을 다시 싣지 않습니다.

미리보기에 `settings.blockId`를 지정하면 주입 직전·직후 채널, `reference_Hz`, `defaults`, 끝점을 포함한 `frequencies_Hz`와 `count`를 받습니다. `aboveRecommendedBand`는 기준의 1/10 초과, `frequencyOutOfRange`는 절반 이상인 주파수 목록(Hz)입니다. 후자는 실행하면 그 점만 실패합니다. 설정 오류는 미리보기 응답의 `error`에 있습니다. `defaults.validRange`가 거짓이면 기본 끝값이 100 Hz보다 작으므로 `from_Hz` 또는 `to_Hz`를 바꿉니다.

진행 중인 스윕이 같은 회로의 다른 측정점 때문에 실행 기록을 만들거나 정리할 차례를 기다리는 동안에도 상태를 조회하고 중지를 요청할 수 있습니다. 이때 중지하면 접수를 기다리던 점은 실행 기록을 만들지 않고 `notRun`으로 남습니다. 이미 측정한 점의 기록 정리가 끝날 때까지 최종 응답은 늦어질 수 있습니다.

상태 응답의 `stage`는 자동 피크 결정 중 `warmup`, 점 실행 중 `points`, 종료 후 `done`입니다. `peak`와 `peakSelection`은 결정 전까지 `null`입니다. `rows`는 주파수 순서이며 `counts`는 `completed`, `running`, `notRun`, `failed`, `canceled`별 점 수입니다. 실행 중인 행에는 `simulatedTime`과 `stopTime`(초), `pointStage`(`warmup`·`settling`·`measurement`), 재측정 횟수 `retryCount`가 있습니다. 완료된 행은 명령행 JSON과 같습니다.

`gainCrossings`, `phaseCrossings`, `summary`는 완료된 이웃끼리만 계산합니다. `gainCrossingStatus`, `phaseCrossingStatus`와 여유 상태는 값이 있으면 `available`, 아직 없으면 `measuring`, 끝까지 없으면 `none`, 적용 대상이 아니면 `notApplicable`입니다. `state`는 `running`·`stopping`에서 `completed`·`failed`·`canceled` 중 하나로 바뀝니다. 상주 요청으로 중지하면 기동 중에도 요약이 남으며, 이미 완료된 값과 중지된 점, 미실행 점을 구분합니다.

`{"op":"runs","file":"buck.litzsim","sweeps":true}`로 저장된 ID 목록 `sweeps`를 받습니다. `sweeps` 대신 `"sweepId":"…"`를 보내면 연결을 다시 연 뒤에도 `sweep`을 읽을 수 있습니다. `sweep.baseRevision`을 현재 작업본 리비전과 비교합니다.

보상기 조회와 예상에는 `file`, `sweepId`, 현재 작업본의 `expectedRevision`을 보냅니다. 저장 전 편집이 있으면 같은 리비전의 `document`를 함께 보냅니다. 생략하면 파일을 읽습니다. 리비전이 다르면 `revisionConflict`입니다.

`settings.target`으로 실행한 스윕도 같은 요청을 씁니다. `tuningCandidates`와 `tuningPreview`는 저장된 루프 이득 쌍을 사용하며, `acResponse`에서 본 응답과 관계없이 저장 파일을 그대로 둡니다. 안쪽 PI의 지령과 이후에 예정된 계단은 저장된 `operatingPoint`로 고정하며 기동을 다시 실행하지 않습니다.

```jsonl
{"op":"tuningCandidates","file":"buck.litzsim","sweepId":"…","expectedRevision":"…"}
{"op":"tuningPreview","file":"buck.litzsim","sweepId":"…","expectedRevision":"…","blockId":"PI","goal":{"frequency_Hz":120,"phaseMargin_deg":94},"only":"summary,warnings,advisory,advisoryMessage,ops,in"}
{"op":"tuningPreview","file":"buck.litzsim","sweepId":"…","expectedRevision":"…","blockId":"PI","ops":[{"op":"setParameter","id":"PI","key":"kp","value":0.05}]}
```

`goal`과 `ops` 중 하나만 보냅니다. 범위만 확인하려면 PI 목표에서 `phaseMargin_deg`를 생략합니다. 정의 안에서 직접 편집할 때는 `ops`와 함께 `in`으로 정의 이름을 보냅니다. 결과의 `ops`, `in`과 현재 문서를 `apply`에 넘기고 같은 설정으로 다시 측정하세요.

## 실행 보관과 정리

응답 지도의 조정 전 실행, 스윕의 각 측정점, 후보 계단 응답은 임시 폴더에서 계산합니다. 측정이 끝나면 원파형을 지우고, 중지·오류·상주 연결 종료 때도 부분 파형을 정리합니다. 이 실행들은 `runs` 목록이나 아래의 보관 개수·용량에 포함되지 않습니다. 직접 실행한 `ac-sweep`과 `step-response`는 기존 보관 규칙을 따릅니다.

회로 파일마다 자동 정리 대상인 실행을 최근 10개까지, 합계 2 GB(2,000,000,000바이트) 이하로 보관합니다. 고정한 실행, 이름을 붙인 실행, 폴더 안에 `runs`가 있는 실행은 개수와 용량에 세지 않고 자동 정리에서도 뺍니다. 크기에는 파형과 회로 스냅샷 등 실행 폴더 안의 파일이 모두 포함됩니다. 새 실행을 접수할 때와 종료되어 결과가 확정될 때 같은 회로 파일 이름(`circuit`)의 정리 대상만 `startedAt` 순으로 비교해, 두 상한을 만족할 때까지 오래된 실행부터 지웁니다. 이 한도를 적용할 때 새 실행과 진행 중(`running`, `stopping`)인 실행은 개수와 크기에 포함하며 삭제 대상에서 제외합니다. 새 실행 하나가 2 GB를 넘으면 그 실행을 남깁니다. 보관 개수와 용량 상한은 고정값입니다. 회로 파일 이름을 바꾸면 이전 이름의 실행은 정리 대상에서 빠집니다.

실행 폴더의 회로 사본(`circuit.litzsim`)을 다시 실행하면 그 안에 별도의 `runs` 폴더가 생깁니다. 안쪽 결과를 보호하기 위해 **실행 삭제**와 `delete`도 바깥 실행을 지우지 않습니다. 안쪽 `runs`가 링크나 일반 파일이거나 비어 있거나 읽을 수 없어도 마찬가지입니다.

안쪽 실행을 모두 지운 뒤에도 잠금 파일과 순번, 스윕 표가 남을 수 있습니다. 바깥 실행까지 지우려면 먼저 안쪽 실행이 모두 끝났는지, 보관할 결과가 없는지 확인하세요. 그런 다음 **해당 실행 폴더 안의 `runs` 폴더만** 직접 지우고 다시 시도하세요. 링크라면 대상 폴더는 그대로 두고 링크만 제거하세요.

실행을 지울 때는 `<runId>.deleting` 폴더를 새로 만들고 실행 ID와 파일 시스템의 폴더 식별값을 표식으로 남긴 뒤, 실행 폴더를 그 안의 `run`으로 옮겨 지웁니다. 같은 자리에 이미 파일이나 폴더가 있으면 원래 실행과 기존 항목을 모두 남깁니다.

삭제가 중단되면 다음 정리 때 표식으로 원래 폴더임을 확인한 경우에만 이어서 지웁니다. `status.json`이 남아 있으면 그 안의 실행 ID도 일치해야 합니다. 옮겨진 실행 안에 `runs`가 있거나, 다른 폴더로 교체됐거나, 상태 파일을 읽을 수 없거나, 이전 표식에 폴더 식별값이 없으면 그대로 두고 표준 오류로 경로를 알립니다. 내용을 확인한 뒤 필요한 파일을 따로 보관하세요.

Windows에서는 폴더 안 파일을 다른 프로그램이 열고 있으면 옮기기가 거부되어 아무 파일도 지우지 않습니다. 자동 정리는 옮기지 못한 실행 때문에 더 최근 실행을 대신 지우지 않습니다. 다른 프로세스가 `status.lock`을 쥐고 있는 실행은 잠금이 풀리기를 기다리지 않고 이번 정리의 개수·크기 계산과 삭제에서 뺍니다. 두 경우 모두 일시적으로 한도를 넘을 수 있으며 다음 접수나 종료 때 다시 정리합니다. 목록(`runs`)을 읽는 도중 다른 프로세스가 실행 폴더를 옮기거나 지우면 그 실행만 빠지고 나머지 실행을 반환합니다. 상주 CLI는 파형 조회나 측정에 필요한 행을 읽은 뒤 파일을 닫습니다. 요청이 끝나면 파형 화면에 표시된 실행도 지울 수 있습니다.

고정은 실행 폴더의 빈 `pinned` 파일로, 이름은 `label.json`으로 표시합니다. `label.json`이 손상돼 이름을 읽을 수 없어도 그 실행은 지우지 않습니다. 이름을 다시 붙이거나 `name RUN_DIR ""`로 지우면 풀립니다. 고정도 되어 있으면 이름을 지워도 남습니다. 0.13.2 이하 버전은 이름을 모르므로, 그 버전에서 같은 회로를 실행하면 이름을 붙인 실행이 지워질 수 있습니다.

| 명령 | 동작 |
| --- | --- |
| `pin RUN_DIR` | 실행을 고정합니다. 응답은 `runId`, `pinned: true`입니다. |
| `unpin RUN_DIR` | 고정을 풉니다. 이름이나 안쪽 `runs`가 있으면 계속 자동 정리에서 빠집니다. 응답은 `runId`, `pinned: false`입니다. |
| `name RUN_DIR NAME` | [이름](#실행마다-바꾼-값)을 붙여 자동 정리에서 뺍니다. `""`이면 이름을 지웁니다. 응답은 `runId`, `name`입니다. 고정 여부는 바뀌지 않습니다. |
| `delete RUN_DIR` | 고정 여부나 이름과 관계없이 끝난 실행 폴더를 지웁니다. 안쪽에 `runs`가 있으면 `runHoldsRuns`로 거절합니다. 진행 중이면 `runInProgress`, 열린 파일 때문에 지우지 못하면 이유를 담은 `runInUse`를 반환하고 폴더는 그대로 둡니다. |

```powershell
& $cli pin $run.runDirectory
& $cli delete $run.runDirectory
```

### 쌓인 실행을 회로별로 비우기

시작 화면의 **저장 공간**은 회로마다 폴더, 마지막 실행, 실행 수, 전체 크기와 비울 수 있는 크기를 큰 순서로 보여 줍니다. 여러 회로를 골라 한꺼번에 비울 수 있습니다. 파형 탭에서는 실행 목록 아래의 **이 회로 비우기…**로 그 회로만 비웁니다. 지운 결과는 되돌릴 수 없습니다.

- 고정하거나 이름을 붙인 실행과 진행 중인 실행은 항상 남습니다. 일괄 실행은 측정까지 끝나야 비울 수 있습니다. 회로가 실행 중이거나 접수 잠금 때문에 확인할 수 없으면 이전에 끝난 일괄 실행도 남깁니다.
- 실행 폴더 안에 `runs`가 있으면 그 실행은 비우지 않고 이유를 알립니다. 실행 폴더의 회로 사본을 열어 다시 실행하면 그 결과가 안쪽 `runs`에 쌓이기 때문입니다. 안쪽 결과가 필요한지 직접 확인하세요.
- 회로마다 마지막에 시작한 실행 하나도 기본으로 남깁니다. 그 실행에 파형이 없으면 파형이 있는 가장 최근 실행을 함께 남깁니다. **마지막 실행 남기기**를 끄면 이 실행들도 지웁니다.
- 결과 옆에 회로 파일이 없으면 **회로 파일 없음**으로 표시하고 마지막 실행도 비웁니다. `runs`가 다른 위치에 연결된 폴더에서는 파일이 없어도 지운 회로인지 알 수 없으므로 **회로 파일 확인 불가**로 표시하고 마지막 실행을 남깁니다.
- 회로 파일, AC 스윕 표와 이전 구조의 실행은 지우지 않습니다.
- 확인한 실행만 지웁니다. 확인 창을 연 뒤 끝난 실행, 고정하거나 이름을 붙인 실행, 다른 폴더로 바뀐 실행은 남습니다. 다른 프로그램이 파일을 쓰고 있으면 그 실행만 건너뛰고 이유를 알립니다.

저장 공간에는 이 플러그인에서 실행을 시작한 폴더와 최근 회로의 폴더가 나옵니다. 최근에 실행한 순서로 최대 200개 폴더를 기억하며 결과가 없어진 폴더는 뺍니다. CLI로만 실행한 폴더 등 목록에 없는 결과는 **폴더에서 찾기…**로 더합니다. 목록에 저장된 새 폴더만 추가한 수에 포함합니다. 찾을 때 다른 위치로 연결된 폴더는 `runs`만 확인합니다.

`runs` 폴더 전체를 다른 드라이브에 연결해도 비울 수 있습니다. `runs/<회로 이름>`이나 실행 폴더만 따로 연결했거나, 폴더 이름이 기록된 회로와 다르면 지우지 않고 이유를 알립니다. 다른 폴더의 `runs`가 이 폴더의 `runs`로 연결되어 있으면, 그 폴더에만 있는 회로가 이 폴더에서는 **회로 파일 없음**으로 보여 마지막 실행까지 비워질 수 있습니다.

CLI의 `clear`는 두 단계로 실행합니다. 먼저 대상과 크기를 확인하고, 응답의 `revision`을 넘겨 그 실행만 지웁니다. 그사이 대상이 달라졌으면 `runsChanged`를 반환하고 아무것도 지우지 않습니다.

```powershell
$plan = & $cli clear buck.litzsim | ConvertFrom-Json
$plan.circuits | Select-Object circuit, runs, sizeBytes, removeBytes
& $cli clear buck.litzsim --expect $plan.revision
```

| 명령 | 동작 |
| --- | --- |
| `clear FILE` | 회로 하나의 대상을 보여 줍니다. 회로 파일이 지워졌어도 이름으로 지정할 수 있습니다. |
| `clear DIR` | 폴더 안 모든 회로의 대상을 보여 줍니다. |
| `--include-last` | 마지막 실행도 대상에 넣습니다. |
| `--expect REV` | 같은 옵션으로 확인한 `revision`의 실행만 지웁니다. 지우지 못한 실행은 `left`에 이유와 함께 나오고 종료 코드는 0이 아닙니다. |

상주 모드와 플러그인 Host는 아래 요청으로 같은 실행 연산을 호출합니다. 상주 CLI의 입력 파이프가 닫히면 해당 세션이 접수한 해석도 중지하고 종료를 확인합니다. 단독 `start`는 명령이 끝난 뒤에도 백그라운드에서 계속 실행됩니다.

| `op` | 필드 |
| --- | --- |
| `start` | 저장한 회로 파일 `file`, 작업본 `document`, `expectedRevision`. 실행은 `file` 옆 `runs/<회로 이름>/`에 만들고 `file`의 이름을 기록합니다. |
| `status`, `stop` | `runId`. 회로 파일 `file`을 함께 전달합니다. |
| `pin`, `unpin`, `delete` | `runId`. 회로 파일 `file`을 함께 전달합니다. |
| `runStorage` | 회로 파일 `file` 또는 폴더 `directory`. 회로별 크기와 지울 수 있는 실행 `removable`(`runId`, 폴더 식별값 `identity`, `sizeBytes`), 기본으로 남길 `lastRuns`를 반환합니다. 항상 남는 실행은 이유별로 `activeRuns`, `keptRuns`, `batchRuns`, `nestedRuns`에 셉니다. |
| `clearRuns` | 회로 파일 `file`, 확인한 실행 `confirmed`(`runId`, `identity`), `keepLast`. `removed`, `sizeBytes`와 남은 실행의 이유 `left`를 반환합니다. |
| `nameRun` | `runId`, `name`. 회로 파일 `file`을 함께 전달합니다. |
| `latestRun` | 회로 파일 `file`. 묶음(`grouped`)에 속하지 않은 가장 최근 실행의 상태를 `run`으로 반환하고, 없으면 `null`입니다. 끝난 실행에는 끝난 시각 `endedAt`(Unix ms)도 있습니다. 순서는 `runs`처럼 시작 시각 `startedAt`을 따릅니다. 열린 화면이 화면 밖에서 시작한 실행을 찾으려고 2초마다 부르므로, 실행마다 시작 시각을 한 번만 읽어 두고 그 뒤에는 가장 최근 실행의 상태만 읽습니다. 파형과 스냅샷은 읽지 않습니다. |
| `compareRuns` | 회로 파일 `file`, 비교할 작업본 `document`(생략하면 저장된 회로). 비교한 회로의 `revision`과 실행 ID별 `changes`를 반환합니다. |
| `runs` | 회로 폴더 `directory`(모든 실행) 또는 회로 파일 `file`(그 파일의 실행) |
| `wave` | `runId`, 이름 배열 `channels`, `from_s`, `to_s`, `pixels`. 회로 파일 `file`을 함께 전달합니다. `runId` 대신 파형 파일 경로 `waveFile`을 주면 그 파일을 읽습니다. |
| `measure` | `runId`, 이름 배열 `channels`, 커서 시각 `from_s`(A), `to_s`(B). [주파수 성분과 두 신호의 비](#주파수-성분과-두-신호의-비)를 구할 때는 `fundamentalFrequency_Hz`도 지정합니다. 회로 파일 `file`을 함께 전달합니다. `runId` 대신 `waveFile`을 줄 수 있습니다. |
| `waveInfo` | 파형 파일 경로 `waveFile`. 행 수 `rows`, 시간 범위 `timeRange`, 시간을 뺀 신호 `channels`(`name`, `unit`)를 반환합니다. 실행 폴더의 결과에서 회로를 확인하면 `circuit`도 반환합니다. |

`wave`와 `measure`에 `waveFile`과 `runId`를 함께 주면 `invalidRequest`, `waveFile`이 없는 파일이면 `ioError`를 반환합니다. 명령행 `litzsim wave`도 `measure`처럼 실행 폴더 대신 파형 파일을 받습니다.

실행 ID는 회로 파일마다 따로 발급합니다. 같은 폴더의 두 회로를 같은 초에 시작하면 `runId`가 같을 수 있습니다. 플러그인은 실행 조회·중지·이름·고정·삭제·파형 요청에 회로 파일 `file`을 함께 보냅니다. 예를 들어 `{"op":"status","file":"buck.litzsim","runId":"20261230-101500"}`으로 조회합니다.

상주 CLI에서는 해당 폴더에서 실행이 하나로 정해지면 `file` 대신 `directory`를 쓸 수 있습니다. 같은 연결에서 시작한 실행이 하나로 정해지면 `runId`만 줘도 됩니다. 여러 회로가 같은 ID를 받았다면 `ambiguousRunId` 오류와 함께 `error.targetId`에 겹친 ID가 담깁니다. 이 연결에서 발급한 ID는 실행을 삭제해도 구분에 사용합니다. 삭제한 실행을 `file`과 함께 조회하면 `unknownRun`을 반환합니다.

플러그인 Host는 파형 조회(`wave`, `measure`)와 배경에서 폴더 전체를 읽는 실행 목록 조회(`runs`에 `directory` 지정)에 코어 응답을 최대 60초 기다립니다. 실행의 시작과 스윕·계단 응답·AC 스윕·응답 지도의 시작, 상태 조회, 중지는 작업을 실행하는 전용 코어로 보내며 역시 60초를 기다립니다. 이 코어를 끝내면 진행 중인 작업도 끝나기 때문입니다. 실행의 `status`와 `stop`은 기록 파일만 쓰므로 편집을 맡는 코어로 보냅니다. 편집·저장과 회로 파일별 `runs`를 포함한 다른 요청의 응답 제한은 3초입니다.
