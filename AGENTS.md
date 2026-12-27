# LitzSim 작업 안내

- [제품 목적](docs/purpose.md)을 읽고 [문서 색인](docs/README.md)에서 맡은 작업에 해당하는 규칙과 [본보기](docs/README.md#작업별-본보기)를 먼저 확인한다.
- 이슈 생성·수정 시 [이슈 작성 규칙](docs/contributing/issues.md)을 먼저 따른다.
- 구현 언어는 Rust다. C++·Qt 1차 MVP는 `archive/qt-cpp-mvp`에 보관했고, 새 구현의 인수 기준은 [Rust 재구축](docs/rebuild.md)을 따른다.
- 1차 제품은 Litzio 플러그인이다. [제품 목적](docs/purpose.md#litzio-플러그인-우선)의 네 경계(코어는 Litzio 무의존·CLI로 동작, 화면은 어댑터로만 Litzio 호출, 데이터는 LitzSim 파일, 핵심 기능은 비서 무의존)를 지킨다.
- 회로의 단자·연결·측정 방향과 편집 연산은 공통 코어가 소유한다. GUI와 AI는 같은 연산을 호출한다.
- 미리보기·가져오기·일괄 실행·화면은 코어의 같은 판정을 쓰고, 저장할 문서는 다시 열 수 있어야 한다.
- 각 작업은 직접 생성하거나 인수한 임시 파일과 실행 폴더만 정리하고, 경로가 모호하면 원래 내용을 보존한다.
- 실패 원인은 오류 코드와 대상 필드로 전달하고, 표시 문구를 해석해 다음 작업을 고르지 않는다.
- 조회 실패·입력 누락·계산 불능은 실제 빈 결과나 정상 기본값과 구별한다.
- 모델 변경은 같은 회로·제어·초기조건에서 검증한다. 정확도와 실행시간을 보고할 때 비교 조건과 미검증 범위를 남긴다.
- 요청을 만족하는 작은 변경을 우선한다. 설계 탐색은 `docs/spikes/`에 기록한다. 새 기록은 그 폴더의 색인([설계·조사](docs/spikes/README.md), [검증·검토](docs/reviews/README.md))에 연결한다.
- 플러그인 UI 변경은 [화면 규칙](docs/ui-rules.md)을 먼저 읽고, 새 자리나 보기는 시안 캡처로 소유자 확인을 받은 뒤 구현한다.
- AI가 작성한 커밋에는 실제 작성 도구와 모델을 `AI-Agent`, `AI-Model` 트레일러로 기록한다.

## Windows 빌드와 시험

- [Windows 툴체인 안내](README.md#windows-툴체인-선택)에 따라 PowerShell에서 `$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"`로 설치된 툴체인만 선택한다. 공유 PC에서 툴체인이나 구성 요소가 없으면 설치하지 말고 작업을 멈춰 관리자에게 알린다. [CLI 빠른 시작](README.md#cli-빌드와-빠른-시작)
- `cargo fmt --all -- --check`, `cargo build --release --workspace --all-targets`, `node scripts/lint.mjs`, `cargo test --release --workspace` 순으로 실행한다.
- [`.node-version`](.node-version)에 지정된 Node.js 버전으로 `node --test "plugin/*.test.mjs"`, `node --test "scripts/*.test.mjs" "scripts/orchestration/*.test.mjs"`, `node scripts/issues.mjs forms --check`를 실행한다.
