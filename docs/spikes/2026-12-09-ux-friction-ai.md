# AI가 CLI로 벅을 만들고 사람에게 넘길 때 막힌 곳

2026-12-09 · [이슈 #493](https://github.com/litzio/litzsim/issues/493) · Windows Release `9b0abdaef9eb`

빈 회로에서 12 V → 5 V 벅을 만들고 전압 루프까지 닫았다. **가장 놓치기 쉬운 실패는 실행이 성공한 두 경우였다.** 저항에 `5V`를 넣어도 5 Ω으로 계산했고, 다이오드를 반대로 꽂은 벅은 경고 없이 평균 0.210 V를 냈다. 반대로 미접속 단자와 대수 루프는 실행이 실패해도 오류에서 곧바로 해당 소자를 찾을 수 있었다.

| 순위 | 실제로 막힌 판단이나 작업 | 심각도 | 작업 |
|---:|---|---|---|
| 1 | 저항에 쓴 전압 단위를 검사했다고 믿으면 잘못된 사양이 그대로 통과한다. | 추측해야 함 | 값 입력·진단 |
| 2 | 역방향 다이오드는 합법적인 연결이다. 목표 전압과 실측을 대조해야 배선 실수를 발견한다. | 추측해야 함 | 벅 검증 |
| 3 | 정착 시간은 마지막 허용대 이탈 시각을 직접 찾아야 했다. 구간 측정 15회를 더 했다. | 호출이 낭비됨 | 부하 스텝 |
| 4 | 교차를 줄인 폐루프 도면에서 소자 이름과 센서 극성 표기가 새로 겹쳤다. | 추측해야 함 | 사람에게 도면 전달 |
| 5 | 저항 다섯 값을 비교하려고 사본 다섯 개, CLI 호출 20회, 별도 표 집계가 필요했다. | 호출이 낭비됨 | 비파괴 스윕 |
| 6 | 한 값을 편집해도 도면 전체가 딸려온다. 이미 받은 도면을 세 번 다시 조회했다. | 호출이 낭비됨 | 편집·배치 |
| 7 | 없는 파라미터 키는 소자와 연산 번호까지 짚지만 올바른 키를 찾으려면 다른 조회가 필요하다. | 거슬림 | 오타 복구 |
| 8 | 사람이 기록 소자 이름을 바꾸면 지난 실행의 채널명이 새 실행에서 끊긴다. 후보를 읽어 한 번에 복구했다. | 거슬림 | 공동 편집·실행 비교 |

## 시험 조건과 작업 결과

Rust 1.100.0, `stable-x86_64-pc-windows-gnu`, PowerShell 7.6, Python 3.13.5 표준 라이브러리로 CLI에 인수를 전달하고 응답을 기록했다. 회로 생성은 `serve/create`, 수정은 `apply`, 해석은 동기식 `run`을 사용했다. 첫 실험은 이슈 본문·README·공개 안내·예제·CLI만 보고 저장소 밖에서 수행했다. 소스와 설문은 H까지 마친 후 읽었다. 이후 같은 폐루프를 360 ms까지 연장해 파일 크기에 따른 조회 범위를 한 번 더 확인했다(G2).

| 작업 | 결과 | CLI 호출 | 실패 응답 | 탐색·되풀이 |
|---|---|---:|---:|---|
| A 빈 파일 → 개루프 | 평균·리플 측정 | 11 | 0 | README → CLI 안내·파일 형식 → 도움말·스키마·소자 4종. 빈 파일 생성 응답에 있는 revision을 다시 조회했다. |
| B 전압 PI·부하 변경 | 언더슈트·정착 구간 측정 | 19 | 0 | 최초 4회 뒤 허용대 판정 15회. 첫 구간 측정 1회 중복. |
| C 예제 해석·수정 | RC의 단일 전압 채널 방향과 전후값 확인 | 7 | 0 | 예제 파일과 inspect.measurements 대조. |
| D 의도한 오류 6종 | 4종 거절, 2종 실행 성공 | 24 | 4 | 편집 때 1종, 실행 때 3종 거절. 성공한 2종은 파형까지 측정. |
| E 다섯 값 스윕 | 표 생성, 원본 SHA-256 동일 | 20 | 0 | 같은 4개 명령을 조건별 반복. |
| F 두 도면 정리 | 개루프 1차, 폐루프 2차 편집에서 기하 진단 해소 | 15 | 0 | layout 도움말과 parts label 조회. 폐루프 첫 수정에서 겹침 2개 발생. 사람의 판독성 평가 미실시. |
| G 구간 조회 | 51,673행에서 33점 반환 | 1 | 0 | runs 안내에서 채널·픽셀 인수 확인. |
| H 저장 충돌과 이름 변경 | 낡은 저장 거절, 새 이름으로 재측정 | 8 | 2 | serve는 종료 0이어도 응답이 실패. 옛 채널 1회 실패. |
| G2 큰 파일 추가 확인 | 1,548,073행에서 같은 구간 33점과 통계 추출 | 5 | 0 | 첫 실험 뒤 크기만 확장. |

총 110회 중 실패 응답 6건(프로세스 종료 코드가 0이 아닌 호출 5건). 도움말과 의도한 실패를 포함했다. 문서 읽기, 복사, 배치 작성·JSON 파싱·해시 계산, 빌드와 Git은 호출 수에서 제외했다. 처음 CLI 안내 앞부분과 파일 형식을 함께 출력했을 때 255줄이 한 번에 나와 도구 표시가 잘렸다. 이후 필요한 항목은 runs 안내의 측정 절로 좁혔다. 실제 명령과 응답 크기는 [순서별 일지](../reviews/assets/493-ux-friction-ai/calls.md)에 있다.

## 무엇을 만들고 무엇을 측정했나

**개루프.** 입력 12 V, 고측 NMOS, 환류 다이오드의 a는 접지·k는 스위칭 노드, 100 µH, 100 µF, 5 Ω이다. PWM은 100 kHz·듀티 5/12, 해석 간격 0.25 µs, 종료 12 ms, 기본 유한 저항 커널·사다리꼴이다. C1.p가 출력, C1.n이 접지다. 마지막 20주기(11.8–12 ms)의 평균 **4.999998 V**, 최솟값 4.998074 V, 최댓값 5.001719 V, **리플 3.646 mVpp**를 얻었다. `measure.frequency_Hz`는 두 커서 간격의 역수다. 여기서 나온 5 kHz는 스위칭 주파수를 측정한 값으로 쓸 수 없다.

**폐루프.** 같은 전력단에서 VS1의 p−n 출력을 5 V 기준에서 빼 PI에 넣었다. `kp=0.025`, `ki=65`, 초기 적분 5/12, 출력 제한 0.03–0.95, 100 kHz `dutyPwm`이다. 6 ms에 5 Ω을 병렬로 연결해 등가 부하를 2.5 Ω으로 바꿨다. 6–12 ms에서 최소 4.317221 V, **5 V 기준 언더슈트 0.682779 V(13.66%)**였다. 부하 변경 후 1.070068 ms 시점부터 끝까지의 최대는 5.100371 V여서 ±2% 밖이고, 1.070801 ms부터는 최소 4.900668 V·최대 5.099266 V로 안이다. 이 두 시각 사이에 정착했다. 측정은 저장한 파형의 선형 보간 기준이고 관측 끝은 12 ms다.

**예제와 스윕.** RC를 택했다. 측정 방향을 모두 추적하고 값 하나만 바꾼 효과를 손계산과 대조하기 쉽기 때문이다. 5 V 직류 전원이 직렬 R1을 거쳐 1 µF를 충전한다. 전기 측정 채널은 `VC_V` 하나다. `inspect.measurements.VC`의 `fromPin:"p", toPin:"n"`과 네트를 대조하면 출력 노드에서 접지 전위를 뺀 값이다. 1 ms 커서에서 R을 1 kΩ에서 2 kΩ으로 바꾸자 3.160618 V에서 1.967350 V로 낮아졌다. 0–1 ms 평균은 각각 1.839382 V, 1.065300 V였다.

| R1 (Ω) | 500 | 750 | 1,000 | 1,500 | 2,000 |
|---|---:|---:|---:|---:|---:|
| 1 ms의 VC_V (V) | 4.323369 | 3.682040 | 3.160618 | 2.432921 | 1.967350 |

**큰 파형.** G2 파일은 24,769,243바이트다. `wave long.litzwave --channel C1_V --from 0.006 --to 0.0061 --pixels 16`은 2,102바이트·33점을, 같은 구간의 `measure`는 418바이트를 반환했다. 구간 평균은 4.612549 V였다. 에이전트는 전체 파형을 받지 않았다. CLI 단발 측정은 내부에서 파일을 읽으며 상주 모드는 읽은 파형을 재사용한다. 디스크 부분 읽기나 메모리 절감은 실측하지 않았다. [명령 구현](../../crates/litzsim/src/commands.rs) · [조회 계약](../guide/runs.md)

## 원인과 복구

아래 번호는 첫 표의 순위다. 빈도는 이번 실험에서 해당 상황을 만난 횟수다. 개선 방향은 소유자가 검토할 이슈 후보이며 사용 빈도의 모집단 추정치는 없다.

### 입력은 유효하지만 의도를 틀릴 수 있다 (1·2)

**1.** D의 `units.litzsim` 사본에서 `setParameter R1 resistance_ohm "5V"`를 적용하고 실행했다. 단위 불일치가 거절될 것이라 예상했으나 응답은 `"warnings":[]`, 평균은 5 Ω 원본과 같았다. 수식 파서는 인식하는 단위 글자를 표기로 허용하고 숫자와 SI 배율을 사용한다. 회로 형식 설명에는 명시돼 있지만 소자 키의 `_ohm`만 보고 검사를 기대할 수 있다. 재현 1/1. 가장 작은 개선은 숫자 입력 도움말에서 단위 글자의 역할을 예시로 알리는 것이다. [수식 파서의 number](../../crates/litzsim-core/src/circuit/expression.rs) · [변수와 수식](../guide/file-format.md#변수와-수식)

**2.** D의 `reversed.litzsim`에서 D1.a·k를 끊어 각각 스위칭 노드·접지로 바꿨다. `parts diode`는 `Anode a to cathode k`를 알려 주고, 역방향 회로의 `inspect`는 `missingPins:[]`였다. `run`의 경고는 비었고 마지막 20주기 평균은 **0.209553 V**였다. 단자·넷이 유효해도 그 배선이 설계자가 의도한 환류 경로인지는 연결 검사만으로 판단할 수 없다. 재현 1/1. 벅 검증 예시에 목표 전압 비교와 a·k 양단의 네트 확인을 함께 두면 오류를 찾을 근거가 생긴다. 완주 시 물리 경고를 다루는 #439와 관련되지만 역극성 자동 판정은 검증하지 않았다. [소자·실행 안내](../guide/cli.md) · [회로 조립 검사](../../crates/litzsim-core/src/solver/assemble.rs)

### 여러 실행이나 시간 범위를 묶는 작업 (3·5)

**3.** B에서 `measure closed.litzwave --channel C1_V --from 0.006 --to 0.012`로 언더슈트는 한 번에 얻었다. 응답에는 `minimum`, `maximum`과 커서 행이 있고 마지막 허용대 이탈 시각은 없다. 시작 시각만 옮긴 구간의 최소·최대가 4.9–5.1 V 안인지 이분 탐색했다. 양 끝 확인 2회와 이분 13회이며, 기존 결과를 재사용하면 양 끝 중 1회는 줄일 수 있다. 끝점만 보고 정착을 선언하면 도중의 재이탈을 놓친다. 부하 스텝 1건. 이 방법을 짧은 측정 예제로 보여 주는 것이 작은 개선이다. #402의 공학 지표와 관련된다. [파형의 measure](../../crates/litzsim-core/src/waves.rs)

**5.** E에서 각 사본마다 `inspect → apply → run → measure`로 값을 설정하고 1 ms 값을 뽑았다. 원본 SHA-256은 전후 모두 `0a821bfe092ac649cc9038cba1343aea84199944ae79687eeb6d3842f9493bfb`였다. 값·회로·파형의 대응은 호출자가 관리한다. 같은 시작 revision을 재사용하면 inspect 4회는 생략 가능하다. 5조건에서 5번 반복했다. 작은 개선은 사본·측정창·채널을 고정하는 짧은 반복 예제다. #400은 비파괴 후보 실행, #401은 스윕, #436은 실행 비교와 각각 겹친다. #403의 회로 조각 재사용은 이번 과제에서 필요하지 않았다. [파일 명령](../../crates/litzsim/src/commands.rs)

### 그림을 고치고 읽을 때 (4·6)

**4.** 각 회로에서 `layout FILE --json`으로 `issues`와 `quality`를 함께 읽었다. 폐루프 원본은 `issues:[]`이면서 교차가 5개였다. Q1의 자세를 바꾸고 부하를 세운 뒤에는 교차가 2개가 되었으나 `R1:id`와 `VS1.p:polarity` 등이 겹쳤다. 센서와 추가 부하 가지를 옮기고, VS1.out–SUM1.in2의 긴 되먹임선을 `Vfb` 라벨 두 개로 갈랐다. 해당 구간을 다시 실행·측정한 최소·최대·평균은 수정 전과 같았다. 단순 교차는 `jumps`와 품질 집계에, 라벨 겹침은 `issues`에 실린다. 교차 감소만으로 성공이라고 판단할 수 없었다(폐루프 1/2차). 도움말에 두 필드를 함께 판독하는 전후 예 하나가 있으면 좋겠다. [품질 계산](../../crates/litzsim-core/src/layout/quality.rs) · [기하 진단](../layout.md)

| 회로·수정 | 교차 | 꺾임 | 길이(격자) | 겹침 | 네트 라벨 |
|---|---:|---:|---:|---:|---:|
| 개루프 최초 → 1차 | 1 → 0 | 9 → 4 | 72 → 59 | 0 → 0 | 0 → 0 |
| 폐루프 최초 → 1차 → 2차 | 5 → 2 → 0 | 13 → 10 → 12 | 170 → 155 → 143 | 0 → 2 → 0 | 0 → 0 → 2 |

**6.** `apply closed.litzsim … --ops F-16.ops.json`의 응답은 21,379바이트이고 다음 `layout`도 18,796바이트였다. 파일 편집 성공 응답에 이미 같은 revision의 `layout`이 들어간다. 도면 수정 3회 전부에서 별도 조회를 반복한 것은 이 조사자의 중복이다. 작은 개선은 편집 예제가 바로 `$edited.layout.quality`와 `$edited.layout.issues`를 읽게 하는 것이다. 출력량 문제는 기존 외부 평가의 선택적 조회 후보와 겹친다. [파일 apply 분기](../../crates/litzsim/src/commands.rs)

### 오류를 보고 다음 입력을 결정할 때 (7·8)

**7.** D에서 저항 키를 `foo`로 잘못 쓴 1회는 `"message":"unknown parameter: foo","operation":1,"targetId":"R1"`로 배치가 취소됐다. 올바른 키는 `parts resistor`에서 찾을 수 있다. 소자 ID와 종류 이름이 달라 에이전트가 이 조회로 넘어갈 단서가 필요하다. 오류에 해당 소자 종류의 조회 명령을 안내하는 정도면 된다. [편집 검사](../../crates/litzsim-core/src/circuit/edit.rs)

**8.** H에서 C1을 Cout으로 바꾼 다음 새 실행에 `measure shared.litzwave --channel C1_V …`를 요청해 한 번 실패했다. `"availableChannels":["time","Cout_V"]`가 있어서 이름을 바꾼 첫 재시도로 복구했다. 이름을 붙인 소자가 신호 식별자에 쓰이므로 지난 실행과 비교할 때는 각각의 run 응답에서 채널명을 읽어야 한다. #436의 실행 비교와 접점이 있다. 오류 응답은 유지하고 비교 예제에 이 사례를 넣는 것으로 충분하다. [기록 규약](../guide/file-format.md) · [파형 조회](../../crates/litzsim-core/src/waves.rs)

### 진단이 바로 통했던 경우

| D에서 만든 오류 | inspect·편집 시점 | run 원문 발췌 | 복구 판단 |
|---|---|---|---|
| 접지 소자 삭제 | 편집 성공, `missingPins:[]` | `Missing reference ground` | 기준 접지를 귀환 네트에 연결할 근거가 충분했다. |
| R1.p 분리 | `missingPins:["R1.p"]` | `Unconnected pins: R1.p` | 분리한 단자와 출력 넷을 다시 잇는 위치가 명확했다. |
| GAIN1과 GAIN2의 입출력을 고리로 연결 | 편집 성공, `missingPins:[]` | `Algebraic loop: GAIN1, GAIN2` | 관련 블록 둘을 찾았다. 어느 연결을 끊어야 하는지는 제어 의도에 달려 있다. |

각각 독립 사본으로 시험했고 거절된 회로를 다시 수리해 실행하는 단계는 측정하지 않았다. 회로 편집 중 불완전한 상태를 허용하고 실행 전 조립·제어 순서 검사에서 거절하므로, 빈 `missingPins`는 실행 가능 판정이 아니다. [전력단 검사](../../crates/litzsim-core/src/solver/assemble.rs) · [제어 루프 검사](../../crates/litzsim-core/src/solver/control.rs)

## 사람과 파일을 주고받는 경계

H는 추가 과제다. 저장된 회로를 넘길 때 오래된 사본이 상대의 편집을 덮는지 확인하려고 넣었다. 첫 `inspect`에서 읽은 document와 diskRevision을 보관하고 다른 호출로 이름을 바꿨다. 옛 값으로 `serve/save`하자 `ok:false`, `diskRevisionConflict`, expected·actual이 돌아왔다. 재조회에서 Cout이 남았고 새 신호로 잰 평균은 원래와 같았다. 단발 명령의 종료 코드와 달리 상주 요청은 매 줄의 `ok`를 검사해야 한다.

- **AI → 열린 화면.** 파일 쪽에서 확인한 것은 정리 전후의 좌표·라벨·단자·기하 진단이다. 화면 코드는 디스크 변경을 inspect하고 충돌이면 pendingDisk에 보관하며, 반영할 수 있으면 같은 코어의 layout으로 다시 그린다. 실제로 열어 본 사람의 가독성은 사람 관점 조사의 몫이다. [편집기의 refreshDisk](../../plugin/editor.jsx) · [변경 판정](../../plugin/rules.js)
- **화면 → AI.** manifest가 비서에게 공개한 Host 연산은 읽기 전용 `local.litzsim.list-open-circuits`다. 빈 객체로 호출하면 최근 활동순 경로·dirty·마지막 활동 시각을 받는다. 동봉 스킬은 dirty일 때 저장을 요청하고 저장된 경로를 CLI로 열도록 한다. 미저장 편집의 내용을 주고받는 기능은 이 경로에서 확인되지 않았다. [manifest](../../plugin/litzio-plugin.json) · [동봉 비서 스킬](../../plugin/bin/SKILL.md)
- **플러그인 내부 경로.** Host는 동봉 실행 파일의 `serve`에 inspect/layout, 편집·undo/redo/save, start/status/stop, wave/measure 등을 중계한다. 비서가 이 내부 목록 전체를 직접 호출한다는 근거는 없다. 이번에는 어댑터 코드만 읽었다. 저장된 벅과 RC를 동봉 CLI로 편집·측정한 기존 Host 실험은 별도 기록에 있다. [Host 어댑터](../../plugin/host.mjs) · [기존 Host 실험](2026-11-30-assistant-cli-trial.md)

## 9개 모델 설문과 대조한 결과

- **방향을 명시할 가치는 확인됐다.** RC는 `measurements`로 방향을 답했고 `parts diode`는 핀 이름과 유한 저항 모델을 설명했다. 잘못 연결해도 실행 가능하다는 설문의 우려는 이번 역다이오드에서 재현됐다.
- **#473 이후에 풀린 부분이 있다.** 처음부터 만든 벅은 소자 조회와 공개 연산표를 사용해 첫 배치로 실행됐다. 채널 오류의 후보도 실제 복구에 쓰였다. 라벨 전기 연결은 `inspect.resolvedPinNets`, 권선비는 `transformerConventions`에 공개돼 있다. CLLLC·턴비를 써야 하는 과제는 이번에 다시 수행하지 않았다. RC 계기 방향 조회는 #473 이전부터 있던 기능이다.
- **이번에 새로 드러난 비용은 실행 후에 집중됐다.** 단위 글자를 검사로 오해한 사례, 정착 시각 탐색, 사본별 결과 집계, 소자 이름 변경 뒤 채널 대조, 공동 저장 충돌은 설문의 첫 파일 통과율로 측정되지 않았다. 좌표를 직접 정해야 한다는 지적은 기하 진단과 라벨 편집으로 일부 해소됐지만, 도면의 읽는 순서를 사람이 승인한 것은 아니다. 제어 블록은 최초에 전력단 위에 두었고 기하 수치가 개선된 뒤에도 도움말의 전력단 아래 배치 관례와 차이가 남았다.
- 파일 규격 2·3단계와 외부 평가 후보는 미승인이다. 이 조사에서 겹친 항목은 라벨 연결과 선택적 조회다. [설문·소유자 결정](2026-12-09-litzsim-format-ai-survey.md) · [#473](https://github.com/litzio/litzsim/issues/473)

## 부록 · 재현과 한계

[시간순 CLI 일지](../reviews/assets/493-ux-friction-ai/calls.md)에는 110회의 인수·종료 코드·출력 크기·발췌가 있다. [배치 파일 모음](../reviews/assets/493-ux-friction-ai/batches.json)에는 실패한 편집을 포함해 실제 사용한 19개 배치의 소자, 좌표, 배선, 파라미터가 있다. 일지 순서대로 수행하되 F 전에 개루프와 폐루프를 각각 보관한다. H의 save에는 이름을 바꾸기 전 inspect의 document와 diskRevision을 넣는다. 아래는 PowerShell에서 최초 회로 두 개를 만드는 예다.

```powershell
# 저장소에서 시작한다. 작업 폴더는 실행할 때마다 새로 만든다.
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
cargo build --release -p litzsim
$cli = (Resolve-Path target/release/litzsim.exe).Path
$cases = Get-Content -Raw -Encoding utf8 docs/reviews/assets/493-ux-friction-ai/batches.json | ConvertFrom-Json -AsHashtable
$work = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid()))
Push-Location $work
try {
    foreach ($name in $cases.Keys) {
        ConvertTo-Json -InputObject $cases[$name] -Depth 10 | Set-Content -Encoding utf8NoBOM $name
    }
    $new = '{"op":"create","file":"open.litzsim"}' | & $cli serve | ConvertFrom-Json
    & $cli apply open.litzsim --expect $new.revision --ops A-00.ops.json
    & $cli run open.litzsim open.litzwave
    & $cli measure open.litzwave --channel C1_V --from 0.0118 --to 0.012
    Copy-Item open.litzsim closed.litzsim
    $opened = & $cli inspect closed.litzsim --json | ConvertFrom-Json
    & $cli apply closed.litzsim --expect $opened.revision --ops B-01.ops.json
    & $cli run closed.litzsim closed.litzwave
    & $cli measure closed.litzwave --channel C1_V --from 0.006 --to 0.012
} finally {
    Pop-Location
}
```

별도의 빈 작업 폴더에서 첨부 배치를 다시 풀어 일지의 110회를 재실행했다. 종료 코드, 도움말 텍스트, JSON 응답은 실행별로 달라지는 `solverThreadCycles`를 제외하고 모두 원 기록과 일치했다. 위 PowerShell 예제도 별도로 실행했다.

Codex 한 모델의 한 세션이다. 처음부터 이슈·대화에서 벅 사양과 사용할 명령 이름을 알았고 README에는 유사한 개루프·폐루프 예제가 소개돼 있었다. 사전 지식이 없는 모델의 성공률이나 호출 시간 분포는 추정할 수 없다. 배치를 일괄 작성하고 구조화 출력을 프로그램으로 읽을 수 있는 환경이어서 수작업 모델의 비용과도 다를 수 있다. Host 실행·화면 조작·시각 승인, PFC 등 복잡한 예제의 모든 신호 추적, 해석 정확도·속도 평가는 이번 실험 범위 밖이다.
