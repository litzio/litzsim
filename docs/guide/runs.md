# 백그라운드 실행과 파형 조회

CLI에서 실행을 시작·조회·중지하고 완료된 실행을 보관하거나 정리하는 방법을 안내합니다.

[CLI 빌드와 빠른 시작](../../README.md#cli-빌드와-빠른-시작)을 참고합니다.

`start`는 저장한 회로 파일 옆 `runs/<runId>/`에 `circuit.litzsim` 스냅샷을 저장하고 별도 감독 프로세스를 띄운 뒤 바로 반환합니다. `runId`는 접수한 로컬 시각 `YYYYMMDD-HHMMSS`(예: `20261128-093015`)이고, 같은 초의 폴더가 이미 있으면 `-1`, `-2`…를 붙입니다. 감독 프로세스가 이어서 해석 프로세스를 시작합니다. 응답의 `runDirectory`를 후속 CLI 호출에 넘기며, `pruned`는 이번 접수에서 [정리](#실행-보관과-정리)한 실행 ID 배열입니다. 같은 회로 폴더에 진행 중인 실행이 있으면 `runInProgress`를 반환합니다.

`runs/active.lock`, `runs/admission.lock`과 실행 폴더의 `status.lock`은 실행이 끝나도 잠금에 다시 쓸 파일로 남습니다.
Windows의 `runDirectory`는 `\\?\`로 시작하는 verbatim 경로로 반환됩니다. 표시용으로 일반 경로가 필요하면 화면에서 변환할 수 있습니다.

```powershell
Copy-Item examples/buck-probe.litzsim buck-probe.litzsim
$run = & $cli start buck-probe.litzsim | ConvertFrom-Json
& $cli status $run.runDirectory
# 상태가 completed에 도달하면 파형을 조회합니다.
& $cli wave $run.runDirectory --channel VP1_V --channel VC_V --from 0 --to 0.001 --pixels 800
# 긴 실행을 중지하려면 다음 명령을 사용합니다.
& $cli stop $run.runDirectory
```

`runs DIR`은 회로 폴더의 실행을 시작 시각 `startedAt`의 최근 순으로 반환합니다. `runs FILE`처럼 회로 파일을 주면 그 파일에서 시작한 실행과 회로를 알 수 없는 이전 형식 실행만 반환합니다. 각 항목은 `status`와 같은 필드, 시작 시각 `startedAt`(Unix ms), 실행한 회로 파일 이름 `circuit`(이전 형식은 `null`), 고정 여부 `pinned`를 가지며, 완료된 실행에는 결과 파일 머리에서 읽은 행 수 `rows`, 시간 범위 `timeRange`, 시간을 뺀 신호 `channels`(`name`, `unit`)가 더해집니다.

```powershell
& $cli runs .
& $cli measure $run.runDirectory --channel VC_V --channel VP1_V --from 0.0002 --to 0.0008
```

`measure`는 `run`으로 만든 파형 파일 또는 완료된 백그라운드 실행 폴더를 받습니다. 두 커서 시각 `from`, `to`(초, 순서 무관)를 받아 신호별로 다음을 반환합니다.

- 각 시각에 가장 가까운 원본 행(`from`, `to`의 `row`, `t_s`, `value`)과 그 차이 `delta`(`to.value − from.value`). 같은 거리면 앞 행입니다.
- 두 시각 사이 구간에서 원본 행을 직선으로 이은 파형의 평균 `average`, RMS `rms`, 최솟값 `minimum`, 최댓값 `maximum`.
- 응답 머리의 `deltaTime_s`(`to − from`)와 `frequency_Hz`(1/|`to − from`|, 두 시각이 같으면 `null`).

구간 양 끝은 앞뒤 원본 행 사이를 선형 보간하고, 결과 시간 범위 밖은 잘라 냅니다. 구간이 결과 밖이면 통계는 `null`입니다. 같은 시각 두 행(불연속)은 잇지 않습니다.

- 구간은 시작 시각에서 오른쪽 극한, 끝 시각에서 왼쪽 극한을 씁니다.
- 두 행 사이는 폭이 0이라 적분에 더하지 않고, 최소·최대에는 두 값을 모두 넣습니다.
- 커서가 정확히 에지 시각이면 왼쪽 극한 행을, 에지 뒤면 오른쪽 극한 행을 가장 가까운 행으로 고릅니다. 두 시각이 같은 구간의 통계도 왼쪽 극한입니다.

`status.json`은 `running`, `stopping`, `completed`, `canceled`, `failed`와 함께 접수 시각 `startedAt`(Unix ms)과 실행한 회로 파일 이름 `circuit`을 기록합니다. `status`와 `stop`은 현재 상태, `simulatedTime`과 `stopTime`(초), `warnings` 배열, 실패 시 `error`를 반환합니다. `stop`은 `stopping`을 접수하고 해석 프로세스 종료를 확인한 뒤 `canceled`로 전이합니다. 완료된 실행에서만 `result.litzwave`를 조회할 수 있습니다.

파형 응답은 요청 범위 `timeRange`와 채널별 `name`, `unit`, `minimum`, `maximum`, `points`를 반환합니다. 각 점의 `row`는 파일의 0부터 시작하는 행 번호이며 `t_s`와 `value`는 원본값입니다. 조회는 양 끝 시각을 포함합니다. 첫 행과 마지막 행, 픽셀 구간별 최솟값·최댓값의 행, 양옆과 값이 다른 피크의 인접 행을 조회 범위 안에서 시간순으로 반환합니다. 같은 시각 두 행에 걸친 피크는 두 행 앞뒤의 행과 비교합니다. 범위에 행이 없으면 극값은 `null`, 점은 빈 배열입니다.

첫 조회는 결과 파일 전체를 메모리에 읽으므로 시간과 메모리가 파일 크기에 비례합니다. 상주 모드는 읽은 결과를 다음 조회에 다시 쓰되, 조회마다 결과 파일의 크기와 수정 시각을 확인해 같은 경로의 파일이 바뀌었으면 새로 읽습니다. Windows 상주 모드에서 160 MB 벅 결과의 첫 조회는 228 ms였습니다.

## 측정 정의 일괄 평가

`measure RUN_DIR --definitions DEFINITIONS.json`은 완료된 실행에 UTF-8 JSON 배열을 적용합니다. 예를 들어 `examples/pfc.litzsim`을 `start`로 실행하고 `status`가 `completed`가 되면 다음 내용을 `pfc-measurements.json`으로 저장해 평가합니다.

```json
[
  {"id":"dc-grid","channel":"Cdc_V","metric":"ripple","window":{"kind":"lastCycles","referencePart":"Vac","count":1}},
  {"id":"dc-switching","channel":"Cdc_V","metric":"ripple","window":{"kind":"lastCycles","referencePart":"Car1","count":20},"limit":{"op":"lte","value":5}}
]
```

```powershell
& $cli measure $run.runDirectory --definitions pfc-measurements.json
```

응답의 `measurements`는 요청 순서대로 한 행씩 반환합니다. 위 예제에서 `Vac` 50 Hz 기준은 약 120–140 ms에서 43.775 Vpp, `Car1` 62.5 kHz 기준은 약 139.68–140 ms에서 4.43201 Vpp이며 5 Vpp 이하를 통과합니다.

- `metric`은 `average`, `rms`, `minimum`, `maximum`, `ripple`(최대−최소)입니다. 같은 원본 파형 구간 통계를 쓰며 전압 리플 단위는 `Vpp`입니다.
- `window.kind`가 `time`이면 `from_s`, `to_s`(초, 순서 무관)를 주고, `full`이면 기록 전체를 씁니다. `lastCycles`의 `referencePart`는 소자 ID, `count`는 양의 정수입니다. 마지막 기록 시각에서 `count / frequency_Hz`초 전부터 계산합니다. 주기 기준은 `pwm`, `dutyPwm`, `digitalPwm`, `carrier`, `sine`입니다. 수식은 완료 실행과 revision이 같은 회로 스냅샷에서 숫자로 평가합니다.
- 선택 필드 `id`, `name`은 결과 행에 돌아옵니다. `limit`을 줄 때는 `op`에 `lte`(이하) 또는 `gte`(이상)를, `value`에 행의 SI 단위로 한계값을 줍니다. 계산값이 있으면 `value`, `unit`, 실제 `from_s`와 `to_s`를 받습니다. 주기 기준을 찾은 행은 `reference`에 `part`, `kind`, `frequency_Hz`를 받습니다.
- `status`는 `measured`(한계 없음), `passed`, `failed` 또는 값이 비는 이유를 담습니다. 구간이 기록 밖에 걸치면 `windowOutsideRecording`을 반환합니다. 그 외에 `missingChannel`, `missingReference`, `unsupportedReference`(가변 주파수 등), `missingReferenceData`(사용할 수 있는 스냅샷 없음), `invalidWindow`, `nonFiniteValue`가 있습니다. 값이 없으면 판정도 보류합니다. 정상상태는 판정하지 않습니다.

단독 `run`의 파형 파일도 `RUN_DIR` 자리에 넘길 수 있습니다. 이때 `time`과 `full`을 평가하고, `lastCycles` 행은 `missingReferenceData`를 반환합니다. 당시의 기준 주파수가 필요하면 스냅샷이 포함된 완료 실행 폴더를 지정합니다.

## 실행 보관과 정리

고정하지 않은 실행은 회로 파일마다 최근 10개만 남깁니다. 새 실행을 접수할 때 같은 회로 파일 이름(`circuit`)의 고정하지 않은 실행을 `startedAt` 최근 순으로 세어 10개를 넘는 오래된 실행부터 지웁니다. 새 실행도 10개에 포함됩니다. 진행 중(`running`, `stopping`)인 실행은 세기는 하지만 지우지 않습니다. 고정한 실행, 다른 회로 파일의 실행, `circuit`이 없는 이전 형식 실행(`나노초-pid-순번` 형식 폴더, 예: `1764300000000000000-12345-0`)은 자동으로 지우지 않습니다. 보관 개수 10은 고정값입니다. 회로 파일 이름을 바꾸면 이전 이름의 실행은 정리 대상에서 빠집니다.

실행을 지울 때는 실행 폴더를 `<runId>.deleting`으로 옮긴 뒤 지웁니다. Windows에서는 폴더 안 파일을 다른 프로그램이 열고 있으면 옮기기가 거부되어 아무 파일도 지우지 않습니다. 자동 정리는 그 실행을 건너뛰고 새 실행을 그대로 접수하며 다음 접수 때 다시 시도합니다. 옮긴 뒤 지우지 못하고 남은 `*.deleting` 폴더도 다음 접수 때 지웁니다. 목록(`runs`)을 읽는 도중 다른 프로세스가 실행 폴더를 옮기거나 지우면 그 실행만 빠지고 나머지 실행을 반환합니다. 상주 CLI가 파형 조회를 위해 읽은 결과는 메모리에 두고 파일을 닫으므로, 파형 화면에서 보고 있는 실행도 지울 수 있습니다.

고정은 실행 폴더의 빈 `pinned` 파일로 표시합니다.

| 명령 | 동작 |
| --- | --- |
| `pin RUN_DIR` | 실행을 고정합니다. 응답은 `runId`, `pinned: true`입니다. |
| `unpin RUN_DIR` | 고정을 풉니다. 응답은 `runId`, `pinned: false`입니다. |
| `delete RUN_DIR` | 고정 여부와 관계없이 끝난 실행 폴더를 지웁니다. 진행 중이면 `runInProgress`, 열린 파일 때문에 지우지 못하면 이유를 담은 `runInUse`를 반환하고 폴더는 그대로 둡니다. |

```powershell
& $cli pin $run.runDirectory
& $cli delete $run.runDirectory
```

상주 모드와 플러그인 Host는 아래 요청으로 같은 실행 연산을 호출합니다. 상주 CLI의 입력 파이프가 닫히면 해당 세션이 접수한 해석도 중지하고 종료를 확인합니다. 단독 `start`는 명령이 끝난 뒤에도 백그라운드에서 계속 실행됩니다.

| `op` | 필드 |
| --- | --- |
| `start` | 저장한 회로 파일 `file`, 작업본 `document`, `expectedRevision`. 실행은 `file` 옆 `runs/`에 만들고 `file`의 이름을 기록합니다. |
| `status`, `stop` | `runId`. 다른 세션에서 시작했다면 회로의 `directory`도 전달합니다. |
| `pin`, `unpin`, `delete` | `runId`. 다른 세션에서 시작했다면 회로의 `directory`도 전달합니다. |
| `runs` | 회로 폴더 `directory`(모든 실행) 또는 회로 파일 `file`(그 파일의 실행과 이전 형식 실행) |
| `wave` | `runId`, 이름 배열 `channels`, `from_s`, `to_s`, `pixels`. 다른 세션에서 시작했다면 `directory`도 전달합니다. `runId` 대신 파형 파일 경로 `waveFile`을 주면 그 파일을 읽습니다. |
| `measure` | `runId`, 이름 배열 `channels`, 커서 시각 `from_s`(A), `to_s`(B). 다른 세션에서 시작했다면 `directory`도 전달합니다. `runId` 대신 `waveFile`을 줄 수 있습니다. |
| `measureDefinitions` | `runId`, 측정 정의 배열 `definitions`. 다른 세션에서 시작했다면 `directory`도 전달합니다. `runId` 대신 `waveFile`을 줄 수 있습니다. 응답은 `measure --definitions`와 같습니다. |
| `waveInfo` | 파형 파일 경로 `waveFile`. 행 수 `rows`, 시간 범위 `timeRange`, 시간을 뺀 신호 `channels`(`name`, `unit`)를 반환합니다. |

`wave`, `measure`, `measureDefinitions`에 `waveFile`과 `runId`를 함께 주면 `invalidRequest`, `waveFile`이 없는 파일이면 `ioError`를 반환합니다. 명령행 `litzsim wave`도 `measure`처럼 실행 폴더 대신 파형 파일을 받습니다.

플러그인 Host는 `status`, `stop`, `pin`, `unpin`, `delete`, `wave`, `measure`에서 `directory` 대신 회로 `file`을 받으면 그 부모 폴더(드라이브 루트 포함)를 씁니다. `start`와 `runs`에는 회로 `file`을 그대로 넘깁니다.
