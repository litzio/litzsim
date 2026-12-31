# Rust 재구축

2026-11-26 · 소유자 결정

C++·Qt로 만든 1차 MVP를 보관하고 Rust로 처음부터 다시 쌓는다. 원격으로 직접 써 본 Qt 편집기의 반응과 메뉴가 기대에 못 미쳤고, 웹 화면 전환을 위해 코어를 Qt에서 분리하는 수술이 어차피 필요했다. 엔진 언어는 Rust로 확정한다. 코드보다 값진 것은 무엇을 어떤 조건으로 검증할지 정한 기준이므로, 그 기준을 새 구현의 인수 조건으로 가져간다.

## 보관 위치

- 브랜치 `archive/qt-cpp-mvp`, 태그 `archive/qt-cpp-mvp-2026-11-26` — 재구축 직전 main(PR #29까지). C++ 엔진, Qt 편집기·파형 창, SVG/PDF 내보내기, 예제 회로와 시험이 그대로 있다.
- `spike/24-web-waveform`, `spike/25-litzio-plugin` — 웹 파형 표시와 Litzio 플러그인 시제품.
- 이슈·PR #1–#29의 논의와 검토 기록은 GitHub에 남아 있다.

[1차 MVP 계획](mvp.md), [Qt 화면 비교](reviews/desktop-shell.md), [MVP 검증 기록](reviews/pfc-validation.md)과 당시 구현을 다룬 탐색 문서는 C++·Qt 1차 MVP 시기의 기록이다. 이 자료에서 참조하는 C++·Qt 소스는 위 브랜치와 태그에서 확인할 수 있다.

## 새 구현이 다시 통과할 기준

같은 회로·제어·초기조건에서 대조한다. 수치는 보관 구현의 측정값이며, 새 구현은 기준을 먼저 정한 뒤 측정한다.

| 영역 | 기준과 근거 |
| --- | --- |
| RC·RLC 해석 | 5 V 계단, 0–5 ms. time-step을 절반으로 줄일 때 해석해 대비 최대 오차가 거의 절반으로 준다(1차 수렴). [MVP 검증 기록](reviews/pfc-validation.md) |
| 이상 벅 | 연속·불연속 전도의 구간 기준해, 전류 피크, DCM 첫 영전류 시각(기준해 83.33 µs). [MVP 검증 기록](reviews/pfc-validation.md) |
| 2상 토템폴 PFC | 같은 제어기·초기조건·부하에서 스위칭·평균 모델의 PWM 주기 평균 RMSE, 전력·저장에너지 잔차. [MVP 검증 기록](reviews/pfc-validation.md), [전력단 모델과 검증 기준](spikes/2026-11-25-converter-models.md) |
| 대용량 파형 | 1,000만 행 × 8신호에서 첫 4 plot ≤ 2 s, 이동·확대 p95 ≤ 33 ms, 단일 피크와 비단조 XY 순서 보존. [MVP](mvp.md), [웹 파형 스파이크](spikes/2026-11-26-web-waveform-spike.md) |
| 편집 반응 | 입력부터 확정 도면 첫 프레임까지 p95 ≤ 100 ms. 편집마다 프로세스를 새로 띄우면 넘고 상주 코어는 통과했다. [Litzio 플러그인 스파이크](spikes/2026-11-26-litzio-plugin-spike.md) |
| 실행 수명 | 긴 실행의 접수·조회·중지 호출이 각각 10초 미만, 실행 중 편집 가능, 중지 후 엔진 종료. [Litzio 플러그인 스파이크](spikes/2026-11-26-litzio-plugin-spike.md) |
| 논문용 회로도 | IEEE 315 계열 기호, 검정 선, 비접속 교차 점프 반원, 최종 폭 88.9/182 mm에서 글자 ≥ 8 pt, 선 0.18–0.25 mm, 접속점 0.6–0.8 mm, 벡터 SVG/PDF. [논문용 회로도 품질 조사](spikes/2026-11-25-schematic-publication-audit.md) |

## 유지하는 결정

- 회로의 단자·연결·측정 방향과 편집 연산은 공통 코어가 소유하고 화면과 AI는 같은 연산을 부른다.
- 화면은 웹(React)으로 만든다. 1차 제품은 Litzio 플러그인이며 단독 실행판은 나중으로 미룬다([제품 목적](purpose.md#litzio-플러그인-우선)의 네 경계를 지켜 나중에 넓힐 수 있게 한다).
- 최우선 검증은 Litzio 위에서 시뮬레이터를 막힘없이 쾌적하게 쓸 수 있는가다.
- 플러그인에는 기본 예제인 개루프 벅 컨버터(`examples/buck.litzsim`)와 폐루프(이중루프) 벅 컨버터(`examples/buck-dual-loop.litzsim`)를 항상 포함한다. 이후 기능을 추가할 때는 그 기능을 보여 주는 예제를 함께 넣는다. 공통 코어가 목록 조회와 읽기를 맡고 화면은 Host에서 받은 경로로 코어에 사본 생성을 요청한 뒤 연다.

## 다시 정할 것

Rust 기반 아키텍처 설계에서 판정한다.

- Rust 코어를 플러그인에 싣는 방식: WASM, 플러그인에 동봉한 실행 파일(상주 프로세스), Node 네이티브 모듈. Litzio는 플러그인 설치 때 네이티브 빌드를 하지 않는다.
- 단독 앱 껍데기(Electron 또는 Tauri)는 단독 배포를 결정할 때 정한다.

## 빌드와 시험

2026-12-17 [소유자 결정 #876](https://github.com/litzio/litzsim/issues/876)으로 [1차 MVP 계획](mvp.md)의 CI 도입 보류를 해제했다. [CI](../.github/workflows/ci.yml)는 `main` 대상 PR, 병합 대기열, `main` push마다 Windows GNU 환경에서 검사를 네 갈래로 나누어 함께 실행하고, 모두 통과해야 `LitzSim Windows` 검사가 통과한다. PR과 `main`은 해석기와 라이브러리만 최적화하는 [`ci` 프로필](../Cargo.toml)로 빌드하고 `main`이 저장한 빌드에서 이어 간다. 병합 대기열과 릴리스 태그는 저장된 빌드 없이 Release로 빌드한다. 어느 쪽이든 실행하는 시험은 같다. [서식 검사·Release 빌드·시험 명령](../AGENTS.md#windows-빌드와-시험)은 로컬에서 기본 시험을 Release로 실행한다. CI의 코어 통합 시험은 독립 기준해 비교도 포함한다. 로컬에서 같은 범위를 검사하려면 빌드와 시험 두 명령에 모두 `--features litzsim-core-tests/reference-comparison`을 붙인다.

코어 통합 시험은 [`crates/litzsim-core/tests`](../crates/litzsim-core/tests/)에 두고 `litzsim-core-tests` 패키지가 [`suite.rs`](../crates/litzsim-core/tests/suite.rs)의 목록대로 실행 파일 하나로 빌드한다. 새 시험 파일은 이 목록에 추가한다. 빠뜨리면 `node scripts/lint.mjs`가 실패한다. 한 파일의 시험만 실행하려면 `cargo test --release -p litzsim-core-tests --test suite <파일 이름>::`을 쓴다.

변경 경로가 모두 `docs/` 아래에 있거나 `.md`로 끝나면 로컬과 CI는 [검사별 입력](../scripts/orchestration/pr-verify.mjs)을 확인해 필요한 검사만 실행한다. CLI 도움말 본문, 릴리스 노트, 플러그인에 동봉하는 스킬 문서가 바뀌면 전체 빌드와 시험을 실행한다. 부품 도움말에서 연결한 문서가 바뀌면 CLI를 빌드하고 도움말 링크를 시험한다. 랜딩 페이지나 그 페이지가 연결한 파일이 바뀌면 랜딩 페이지 검사도 실행한다. 어느 검사에도 쓰이지 않는 안내 문서만 바뀌면 빌드와 시험을 생략한다. 삭제와 이름 변경 전 경로도 포함하며 CI에서 판정에 실패하면 전부 실행한다.

병합은 GitHub 병합 대기열이 한다. 대기열은 최신 `main`과 앞선 PR까지 합친 결과를 검사하고 통과하면 병합한다. 위험한 PR을 미리 확인하거나 충돌을 재현할 때는 `node scripts/orchestration/pr-verify.mjs --pr <번호>`로 현재 `main`과 합친 결과를 로컬에서 검사한다.

`node scripts/orchestration/pr-gate.mjs --pr <번호>`로 병합 조건을 확인한다. 문서만 바꾼 PR도 `LitzSim Windows` 검사가 정확히 하나 있어야 하며 결과는 `SUCCESS`여야 한다. 조건을 만족한 PR은 `--enqueue --note-file <기록 파일>`을 붙여 기록을 댓글로 남기고 대기열에 넣는다. 출력은 대기열 상태이며 병합 완료를 뜻하지 않는다. 기록의 첫 줄에는 `독립 리뷰: APPROVE <head>`의 `<head>` 자리에 현재 PR의 40자리 커밋 SHA 전체를 쓴다. 리뷰를 생략하면 `독립 리뷰: 생략 — <사유>`로 이유를 남긴다.

## Windows x64 플러그인 배포

[Rust 플러그인 아키텍처](spikes/2026-11-26-rust-plugin-architecture.md)에서 정한 [로컬 폴더 설치](../README.md#외부-pc에서-설치하기)는 그대로 지원한다. Windows x64에서 ZIP을 만들 때는 아래 명령을 사용한다. `--tag`는 선택 사항이며 지정하면 빌드 전에 `plugin/litzio-plugin.json`의 버전 앞에 `v`를 붙인 값과 대조한다. 버전이 맞으면 `target/plugin/`에 설치 폴더 내용이 담긴 ZIP과 `.zip.sha256`을 만든다. 태그를 주면 [변경 내역](../CHANGELOG.md)에서 그 버전의 절을 찾아 `litzsim-<버전>-notes.md`로 쓰고, 절이 없으면 실패한다. 버전을 올리는 PR에서 그 버전의 절을 함께 쓴다(`cargo test -p xtask`가 플러그인 버전의 절이 있는지 확인한다).

ZIP에는 Windows GNU의 기본 CPU 범위를 유지하고 전체 링크 최적화(`dist`)와 PGO를 적용한다. Windows의 `curl.exe`와 GitHub 다운로드 연결이 필요하다. 파형 대조에는 [지정된 Node.js](../.node-version)와 `tar.exe`도 필요하다. 저장소 루트에서 아래 명령을 차례로 실행한다. 다른 브랜치에서도 그 브랜치의 소스와 예제로 새로 학습한다.

아래 설치 명령은 배포용 툴체인이 없는 깨끗한 환경에서 한 번만 실행한다. 이미 설치돼 있으면 설치 줄을 건너뛰고, [공유 PC의 툴체인 규칙](../README.md#windows-툴체인-선택)을 따른다.

```powershell
$env:RUSTUP_TOOLCHAIN = "1.100.1-x86_64-pc-windows-gnu"
rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --component llvm-tools
cargo xtask plugin --zip
cargo build --release --locked --package litzsim --target-dir target
node scripts/check-dist-waveforms.mjs
```

[ZIP 빌드](../xtask/src/pgo.rs)는 `llvm-profdata.exe`, Rust 1.100.1의 `profiler_builtins` 소스, llvm-mingw 20261215의 msvcrt x64 ZIP과 그 안의 LLVM 23 계측 라이브러리를 SHA-256으로 확인한다. GNU에 없는 런타임 크레이트를 컴파일할 때만 `RUSTC_BOOTSTRAP=profiler_builtins`를 설정한다. 이 런타임은 계측판에만 연결한다.

계측판으로 `examples/`의 `pfc`, `obc-switch`, `digital-pwm-buck`을 순서대로 한 번씩 실행한다. 이번 실행의 세 프로파일만 병합해 최종 CLI를 다시 빌드한다. 해시 불일치, 학습 실패, 빈 프로파일은 배포를 중단한다. 프로파일을 저장소에 넣지 않는다. 기본 `release`와 로컬 설치용 `cargo xtask plugin`은 이 절차를 거치지 않는다.

마지막 명령은 ZIP에서 꺼낸 CLI와 기본 `release`로 하위 폴더를 포함한 모든 예제를 실행한다. 비어 있지 않은 파형의 바이트와 SHA-256, 경고와 한계 알림 전체가 각각 같아야 한다.

태그를 푸시하기 전에 [배포용 Rust 버전과 도구 확인](#배포용-rust-버전과-도구-확인)을 거쳐 로컬에서 ZIP을 만든다.
ZIP을 풀고 실행 중인 Litzio Host를 지정해 `litzio plugins validate <압축을 푼 폴더> --host <origin> --json`을 실행한다. 결과의 `valid`가 `true`인지 확인한다.

소유자 승인 후 새 버전 태그를 푸시하면 [릴리스 작업](../.github/workflows/plugin-release.yml)이 같은 CI를 호출한다. 태그에서는 전체 검사를 통과해야 ZIP과 체크섬을 만들고 GitHub Release에 올린다. 그 버전의 변경 내역 절을 Release 설명으로 쓴다. 기존 릴리스는 덮어쓰지 않는다. 공식 카탈로그 등록은 공개된 ZIP의 태그와 SHA-256을 고정하는 별도 PR로 진행한다.

### 배포용 Rust 버전과 도구 확인

Rust를 올릴 때는 [배포 작업](../.github/workflows/plugin-release.yml)의 `RUSTUP_TOOLCHAIN`과 [pgo.rs](../xtask/src/pgo.rs)의 버전 검사·오류 문구, 이 문서와 README의 설치 명령을 함께 갱신한다. 새 Rust 태그의 `profiler_builtins` 소스 주소를 바꾸고, 내려받은 소스와 새 툴체인의 `llvm-profdata.exe`에 `Get-FileHash -Algorithm SHA256`을 실행해 두 해시를 갱신한다. `rustc -vV`에서 LLVM 주 버전이 바뀌었으면 이에 맞는 llvm-mingw 버전과 다운로드 주소, ZIP 내부 경로를 바꾸고 ZIP과 추출한 계측 라이브러리의 해시도 각각 갱신한다. 일반 CI는 `stable`을 사용하므로 통과해도 고정 버전의 배포 빌드는 검증되지 않는다. **태그를 푸시하기 전에** 위 명령으로 배포용 툴체인을 선택해 로컬에서 `cargo xtask plugin --zip`을 실행하고 일반 `release`와 전체 예제 대조까지 통과하는지 확인한다.
