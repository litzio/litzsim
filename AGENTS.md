# LitzSim 작업 안내

[제품 목적](docs/purpose.md)을 읽고, [문서 색인](docs/README.md)에서 맡은 작업의 규칙과 [본보기](docs/README.md#작업별-본보기)를 골라 읽는다. 요청을 만족하는 작은 변경을 우선한다.

## 코어와 데이터

- 1차 제품은 Litzio 플러그인이다. Rust 코어는 Litzio 없이 CLI로 동작하고, 화면은 어댑터로만 Litzio를 부른다. 회로와 결과는 사용자 폴더의 LitzSim 파일로 두고, 핵심 기능은 비서 없이 된다.
- 단자, 연결, 측정 방향, 편집 연산은 코어가 소유한다. 화면, 미리보기, 가져오기, 일괄 실행, AI는 코어의 같은 판정과 연산을 쓴다. 저장한 문서는 다시 열 수 있어야 한다.
- 실패는 오류 코드와 대상 필드로 전달하고, 표시 문구를 해석해 다음 작업을 고르지 않는다. 조회 실패, 입력 누락, 계산 불능을 빈 결과나 정상 기본값으로 보이게 하지 않는다.
- 직접 만들거나 인수한 임시 파일, 실행 폴더, 프로세스만 정리한다. 자기 것인지 모호하면 그대로 둔다.

## 작업별 확인

- 해석기와 소자 모델은 같은 회로, 제어, 초기조건으로 전후를 [비교](docs/reviews/release-criterion/README.md)하고 정확도, 실행시간, 비교 조건, 미검증 범위를 남긴다. 허용오차와 기준해는 결과를 보기 전에 정하고 결과에 맞춰 바꾸지 않는다.
- 화면을 바꾸기 전에 [화면 규칙](docs/ui-rules.md)을 읽는다. 새 자리와 보기, 기존 자리의 역할 변경은 시안 캡처로 소유자 확인을 받은 뒤 구현하고, `node scripts/verify-ui.mjs`로 [실제 Host에서 확인](docs/contributing/verify-ui.md)한다.
- 설계 탐색은 `docs/spikes/`에 기록하고, 새 기록은 [그 폴더의 색인](docs/README.md#지난-설계와-검증-기록)에 연결한다.
- 이슈는 [작성 규칙](docs/contributing/issues.md)을 따른다. 공개 저장소이므로 커밋, 문서, 캡처, 이슈, PR에 로컬 경로와 계정·PC 이름을 남기지 않는다.
- AI가 작성한 커밋은 직접 만든 merge까지 UTF-8 메시지 파일(`git commit --file`)로 쓰고, 마지막 trailer 블록에 실제 도구와 모델을 `AI-Agent: <도구>`, `AI-Model: <제공사>/<모델>`로 한 번씩 적는다. `Co-Authored-By`와 "Generated with" 문구는 넣지 않는다. 허용 표기는 [PR 게이트](scripts/orchestration/pr-gate.mjs)가 정한다.

## Windows 빌드와 시험

PowerShell에서 [`.node-version`](.node-version)의 Node.js와 아래 툴체인을 쓴다. 공유 PC에서는 린트가 설치를 권해도 `rustup`으로 설치하거나 갱신하지 않는다. 다른 작업의 빌드와 전후 비교가 깨진다. 없는 구성 요소가 있으면 멈추고 관리자에게 알린다([툴체인 안내](README.md#windows-툴체인-선택)).

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
cargo fmt --all -- --check
cargo build --release --workspace --all-targets
node scripts/lint.mjs
cargo test --release --workspace
node --test "plugin/*.test.mjs"
node --test "scripts/*.test.mjs" "scripts/orchestration/*.test.mjs"
node scripts/issues.mjs forms --check
```

전체 검사는 위 순서로 실행한다. 플러그인 시험은 앞에서 빌드한 CLI를 쓴다. 문서만 바꿨으면 [필요한 검사](docs/rebuild.md#빌드와-시험)만 고른다.
