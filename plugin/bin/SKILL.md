---
name: "회로 편집·해석"
description: "저장된 .litzsim 회로를 편집하고 시뮬레이션을 실행해 파형을 측정합니다."
---

이 SKILL.md가 설치된 디렉터리의 `litzsim.exe`를 절대 경로로 호출한다. PowerShell에서는 SKILL.md의 부모 경로와 `litzsim.exe`를 `Join-Path`로 합치고 `& $cli`로 실행한다. 이 파일은 Host가 스킬과 함께 설치한다.

저장된 `.litzsim` 파일을 CLI로 읽어 소자·단자·revision을 확인하고, 필요한 편집을 CLI 연산으로 적용한 뒤 실행하고 파형을 측정한다. 열린 편집기의 미저장 변경은 다룰 수 없다. 회로 파일을 직접 수정하지 말고 CLI 편집 연산을 사용한다.

경로를 모르면 Litzio 비서 도구 `invoke_plugin_operation`으로 `local.litzsim.list-open-circuits`를 빈 입력 `{}`으로 호출한다. 결과는 최근 조작 순이다. 대상이 여러 개라 식별하기 어렵거나 목록이 비어 있으면 사용자에게 대상을 확인한다. 대상의 `dirty`가 참이면 사용자에게 저장을 요청한 뒤 진행한다.

명령 목록은 동봉 CLI의 `--help`에서, 입력 형식과 예제는 각 명령의 `--help`에서 안내하는 방법으로 확인한다.

여러 측정은 `measure RUN_DIR --definitions DEFINITIONS.json`으로 완료 실행에 적용한다. 마지막 N주기로 측정할 때는 해당 회로 스냅샷이 들어 있는 완료 실행 폴더를 넘기고, 각 행의 구간·기준·상태를 읽는다.

빈 회로 파일은 `litzsim serve`의 표준 입력에 `{"op":"create","file":"circuit.litzsim"}`을 한 줄로 보내 만든다. 응답의 `revision`을 `apply`에 쓴다.

회로를 만들거나 크게 고치기 전에 동봉 CLI의 `layout --help`에서 배치 규칙 8개를 읽는다. 전력이 여러 단을 지나면 입력부터 부하까지 왼쪽에서 오른쪽으로, 제어는 전력단 아래에 루프별로 왼쪽에서 오른쪽 한 줄로 배치한다. 전력부와 제어부 사이를 길게 가로지르는 게이트 신호와 센서 출력은 같은 이름의 네트 라벨 두 개로 잇는다.

편집 뒤 `layout FILE --json`의 `quality` 또는 `apply`의 `layout.quality`를 읽는다. `issues`의 겹침 대상을 찾아 배치를 고치고, `labelCandidates`에서 교차가 많거나 긴 신호 배선을 찾아 라벨로 이을지 검토한 뒤 다시 계산해 확인한다.

`parts`에서 전체 소자 종류를 찾고 `parts TYPE`에서 단자, 새 소자의 파라미터, 단위, 기록과 부호 규약을 확인한다. `inspect FILE --json`의 `pinNets`는 저장 네트이고 `resolvedPinNets`는 라벨을 합쳐 해석에 쓰는 네트다. 이상 변압기의 권선비와 점 단자는 `transformerConventions`에서 확인한다. 실패하면 `error`의 단자·소자 종류·파형 채널 후보 또는 `recordable`과 `alwaysRecorded`를 확인한다.

제어 배선은 `inspect FILE --json --only signalFlow`로 출력 단자에서 입력 단자들까지 따라간다. `inspect`, `layout`, `apply`의 `--only`에는 `quality,issues`처럼 최상위 필드 이름을 쉼표로 구분해 넘긴다. 편집 뒤 영수증과 새 문서 revision만 필요하면 `apply`에 `--only receipt`를 붙인다.

노드 전압계의 연결별 기록은 `parts voltageProbe`의 `recordingCases`에서, 연결이 확인된 기록 오류의 채널 이름과 단위는 `alwaysRecordedChannel`에서 확인한다. 실제 실행의 채널 이름과 단위는 `run`의 `channels`를 읽는다. 전달함수는 `defaultParameters`의 수식으로 시작하거나, `parameters`의 `usedWhen`에 따라 분자와 분모 계수 쌍을 사용한다.

해석 감사가 필요하면 `run FILE OUT --kernel exact`의 JSON 응답 또는 `start FILE --kernel exact`로 시작한 `status RUN_DIR`의 완료 응답에서 `audit`를 읽는다. 값과 단위, 최대값의 시각과 관련 소자를 함께 전달한다. `auditStatus`가 `skipped`이거나 `linearResidual.status`가 `unmeasured`이면 해당 감사가 계측되지 않았다고 설명한다. `commutation.unresolvedIntervals`가 비어 있지 않거나 `commutation.gridChanges`가 0이 아니면 다이오드 전환이 스텝에 좌우된 구간이 있다고 알리고, `timeStep_s`를 절반으로 줄인 실행과 대조하도록 안내한다.
