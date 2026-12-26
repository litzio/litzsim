# LitzSim 문서

새 작업이 따르는 규칙과 사용 안내만 모았다. [제품 목적](purpose.md)을 읽고, 아래에서 맡은 작업에 해당하는 문서만 골라 읽는다.

## 작업별 규칙

| 작업 | 문서 | 여기서 답하는 질문 |
| --- | --- | --- |
| 이슈를 쓰거나 고칠 때 | [이슈 작성 규칙](contributing/issues.md) | 이슈를 어떤 정보로 등록하고 검사하는가? |
| 도면 배치와 배선 | [회로도 기하 규약](layout.md) | 회로도 좌표, 단자, 교차, 라벨, 진단을 어떻게 해석하는가? |
| 부품 기호 | [부품 기호와 배치 규칙](design-rules.md) | 새 부품의 기호·단자와 회로 배치를 어떻게 정하고 배선을 어떻게 그리는가? |
| 플러그인 화면 | [편집기 화면 규칙](ui-rules.md) | 기능별 자리와 용어를 어떻게 정하고 새 자리를 어떻게 승인받는가? |
| 화면 동작 확인 | [실제 Host에서 화면 확인하기](contributing/verify-ui.md) | 예제를 실행해 파형을 확인하고 다른 화면 조작을 추가하려면 어떻게 하는가? |
| 해석기와 소자 모델 | [해석기 회귀 검증](reviews/release-criterion/README.md) | 예제 관측량과 실행시간의 전후 차이를 어떻게 확인하고 PSIM과 언제 다시 대조하는가? |
| 수치·성능 목표, CI, 배포 | [Rust 재구축](rebuild.md) | 무엇을 보관했고, 새 구현은 어떤 기준을 다시 통과해야 하는가? |
| 랜딩 페이지 | [랜딩 페이지](../site/README.md) | 소개 페이지를 어떻게 고치고, 그림·데이터·글꼴을 어떻게 다시 만들며, 수치의 근거는 어디인가? |

`*.litzsim` 규격은 [LitzSim 파일 형식](guide/file-format.md)이 정한다.

## 사용 안내

- [화면에서 회로 편집하기](guide/editor.md)
- [AC 스윕과 보드선도](guide/editor.md#ac-스윕과-보드선도)
- [계단 응답 비교](guide/editor.md#계단-응답)
- [화면에서 파형 보기](guide/waveform.md)
- [CLI로 회로 편집·해석하기](guide/cli.md)
- [CLI로 해석 간격과 모델을 바꿔 결과 비교하기](guide/compare-runs.md)
- [제어 신호와 제어 블록](guide/control.md)
- [단일단 OBC의 전력 전달과 전류 제어](guide/obc-single-stage.md)
- [단일단 OBC · 기초 블록 변조](guide/obc-single-stage-primitive.md)
- [디지털 PWM](guide/digital-pwm.md)
- [백그라운드 실행과 파형 조회](guide/runs.md)
- [LitzSim 파일 형식](guide/file-format.md)
- [버전별 변경 내역](../CHANGELOG.md)

## 지난 설계와 검증 기록

결정의 이유나 과거 측정값이 필요할 때만 [설계와 조사 기록](spikes/README.md), [검증과 검토 기록](reviews/README.md)의 질문 열에서 찾는다. 새 기록은 그 폴더의 색인에 연결한다.

## 현재 코드 진입점

- 회로 파일 열기와 저장은 [`circuit::open`과 `circuit::save`](../crates/litzsim-core/src/circuit/file.rs)에서 시작한다.
- 파일 내용 읽기는 [`Document::read`](../crates/litzsim-core/src/circuit/mod.rs)에서 처리한다.
- 회로 편집 연산의 종류는 [`Operation`](../crates/litzsim-core/src/circuit/edit.rs)에 정의한다.
- CLI 명령과 상주 요청은 [`file_command`와 `serve_request`](../crates/litzsim/src/commands.rs)에서 받는다.
- 기본 해석은 [`simulate`](../crates/litzsim-core/src/solver.rs)에서 [유한 저항 f64 커널](../crates/litzsim-core/src/solver/finite_switch.rs)로 들어간다. 삭제한 정확 커널의 코드는 보관 가지 `archive/exact-kernel`에 있다. 기기는 [`assemble`](../crates/litzsim-core/src/solver/assemble.rs)에서 조립한다.
- 회로도 기호의 획과 배치 좌표는 [`strokes`와 `geometry`](../crates/litzsim-core/src/layout/symbols.rs)에서 계산한다.
- 플러그인 화면은 [`Screen`](../plugin/screen.jsx)에서 시작한다.
- 회로 편집 화면은 [`Editor`](../plugin/editor.jsx)에서 구성한다.
- 플러그인 묶음은 [`package_plugin`](../xtask/src/main.rs)에서 만든다.
