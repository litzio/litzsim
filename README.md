# LitzSim · 리츠심

[소개 페이지](https://litzio.github.io/litzsim/) · [English](https://litzio.github.io/litzsim/en/) · [변경 내역](CHANGELOG.md)

사람과 AI가 같은 회로도를 편집하고 실험을 재현하는 오픈소스 전력전자 시뮬레이터를 개발합니다.

첫 예제는 양방향 온보드 충전기(OBC)입니다. 엔지니어가 회로에서 선택한 가지에 AI가 센서나 필터를 넣고, 변경한 회로에서 스위칭 모델과 평균 모델의 응답을 비교하는 것이 목표입니다. 첫 제품은 [Litzio](https://github.com/litzio/litzio) 플러그인입니다.

## 현재 상태

**Rust로 다시 만드는 중입니다.** Litzio 플러그인 화면에서 회로를 새로 만들거나 열어 편집하고, 저장한 뒤 실행·중지하고, 실행 중이거나 완료된 파형과 중지 시점까지 기록한 파형을 회로별 **파형** 탭에서 볼 수 있습니다. 재구축 기준은 [Rust 재구축](docs/rebuild.md)에 있습니다.

[회로 편집기](docs/guide/editor.md)에서 빈 격자를 클릭해 배선을 꺾고, 도선을 선택해 분기점과 선분을 끌어 옮길 수 있습니다. T자 배선의 가지를 옆으로 밀면 분기점도 기존 도선을 따라 움직입니다. 소자를 옮기면서 고정선을 지킬 수 없으면 자동 배선으로 바뀔 네트에 점선 띠가 나타납니다. 고정선을 풀어도 이을 수 없는 단자가 있으면 이동은 허용하고 [도면 진단](docs/layout.md)에 배선 실패를 남깁니다. 놓은 뒤 `Ctrl+Z` 한 번으로 위치와 선 모양을 함께 되돌립니다. 도선을 우클릭하면 해당 네트를 자동 배선으로 되돌릴 수 있습니다. 자동 배선은 비교기 입력 쌍이나 하프브리지의 두 스위치 사이에 [T자 분기](docs/layout.md#레일과-교차-줄이기)를 만들 수 있습니다.

도면에 **배선 실패**가 남아 있어도 [빈자리에 소자를 추가하거나 연결하지 않은 소자를 삭제](docs/guide/cli.md#네트-경로-고정과-자동-복귀)할 수 있습니다. 기존 단자 연결과 고정선은 유지됩니다.

[단상 SOGI-PLL](examples/sogi-pll.litzsim)에서는 51 Hz 사인 전압에 동기화되는 과정과 [적분기 순환](docs/guide/control.md#적분기-한계-동작)으로 만든 위상을 확인할 수 있습니다.

[s-수식 벅](examples/buck-s-variables.litzsim)에서는 PI와 필터를 변수로 정의하고 전달함수 블록에 `Gc*Gf`를 입력합니다. [변수 보기](docs/guide/editor.md)에서 숫자와 s-수식을 따로 접고, 계산된 계수와 변수명을 번갈아 볼 수 있습니다. [파일 형식 v37](docs/guide/file-format.md#전달함수)은 블록당 8차까지 지원합니다.

변수 보기에서 이름을 고치면 그 변수를 쓰는 소자 값과 수식도 함께 바뀝니다. [CLI의 `renameVariable`](docs/guide/cli.md#편집-연산)로도 같은 편집을 할 수 있습니다.

[변수 보기](docs/guide/editor.md)에서 서브회로 블록을 펼치면 그 블록에만 쓸 값을 정할 수 있습니다. 블록 이름이나 정의 이름으로도 찾을 수 있고, 값을 비우면 정의의 기본값으로 돌아갑니다.

[스윕 탭](docs/guide/editor.md#파라미터-스윕)에서 한 부품의 값이나 숫자 변수를 바꿔 가며 측정값을 비교하고, 고른 조건의 파형을 열거나 그 값을 작업본에 적용할 수 있습니다. 결과 표에서 조건을 바꾸려면 **설정 ⌄**을 누릅니다. 회로 탭이나 창을 닫아도 Litzio Host가 실행 중이면 스윕은 계속되며, 같은 회로 파일을 다시 열면 진행 상황과 결과 표를 볼 수 있습니다.

첫 파형이 기록되거나 실행이 완료되면, 나란히 볼 공간이 있을 때 회로 편집을 이어가며 새 **파형** 탭을 볼 수 있습니다. [회로도에서 소자를 우클릭](docs/guide/editor.md#회로도에서-그래프에-신호-추가하기)해 기록된 신호를 기존 그래프나 새 그래프에 추가할 수 있습니다. 같은 회로를 다시 실행하면 열린 파형 탭이 새 실행으로 바뀌어 첫 기록부터 파형을 그립니다. 소자 위치나 선 모양만 바꾸거나 [파일 형식 버전만 올라가면](docs/guide/runs.md) 기존 파형을 현재 회로의 결과로 유지하고, 소자 값이나 기록 설정을 바꾸면 **이전 결과 · 회로가 바뀜**을 표시합니다. 긴 실행에서는 해석 시작 10 ms 뒤부터 첫 구간의 기록을 요청하므로, 실행 중에도 [기록된 구간을 조회](docs/guide/runs.md)할 수 있습니다.

[파형 탭의 실행 기록](docs/guide/waveform.md)에서 결과 파일이 없거나 손상된 실행은 시각 아래에 이유가 표시됩니다. 같은 회로의 다른 실행을 고르면 그 파형을 볼 수 있습니다.

C++·Qt로 만든 1차 MVP(회로 편집기, 해석 엔진, 파형 창, 논문용 SVG/PDF 내보내기)는 [`archive/qt-cpp-mvp`](https://github.com/litzio/litzsim/tree/archive/qt-cpp-mvp) 브랜치와 `archive/qt-cpp-mvp-2026-11-26` 태그에 보관했습니다.

## 외부 PC에서 설치하기

Windows x64와 플러그인 SDK 0.65.0 이상을 포함한 Litzio가 필요합니다. 공개판은 0.0.6-beta.10부터 이 조건을 충족합니다.

### 공식 배포처에서 설치하기

1. 작업 막대에서 **플러그인**을 누르고, 사이드바의 **공식 배포처**에서 **LitzSim**을 고릅니다.
2. 상세 탭에서 **설치**를 누르고 **믿고 설치**를 선택합니다.
3. 작업 막대에서 **LitzSim**을 엽니다. **예제** 카드를 눌러 사본을 만들거나 **새 회로…**로 시작합니다. 기존 회로는 Litzio 탐색기에서 `.litzsim` 파일을 눌러 엽니다.

### Releases의 ZIP으로 설치하기

1. [Releases](https://github.com/litzio/litzsim/releases/latest)에서 `litzsim-<버전>-win32-x64.zip`을 받아 새 폴더에 압축을 풉니다.
2. 작업 막대에서 **플러그인**을 누르고, 사이드바의 **더 보기 → 폴더에서 추가…**에서 `litzio-plugin.json`이 바로 들어 있는 폴더를 선택합니다.
3. 사이드바의 **설치됨**에서 **LitzSim**을 고릅니다. 상세 탭에서 스위치를 켜고 **신뢰하고 켜기**를 선택합니다.
4. 작업 막대에서 **LitzSim**을 엽니다.

### 소스에서 빌드하기

PowerShell에서 [Windows 툴체인을 선택](#windows-툴체인-선택)한 뒤 같은 세션에서 저장소를 복제하고 플러그인을 빌드합니다.

```powershell
git clone https://github.com/litzio/litzsim.git
cd litzsim
cargo xtask plugin
```

명령이 출력한 `target/plugin/litzsim/` 폴더를 [ZIP으로 설치할 때](#releases의-zip으로-설치하기)의 2번부터 같은 순서로 추가합니다.

`cargo xtask plugin`은 로컬 설치 폴더를 만듭니다. 배포처에 게시할 때는 `litzio plugins publish target/plugin/litzsim --to <배포처> --min-sdk 0.65.0`으로 꾸러미와 목록에 최소 SDK를 기록합니다.

[배포용 ZIP](docs/rebuild.md#windows-x64-플러그인-배포)에는 전체 링크 최적화와 프로파일 기반 최적화(PGO)를 적용합니다. ZIP을 만들 때만 고정 버전 `1.100.1-x86_64-pc-windows-gnu`와 `llvm-tools`, Windows의 `curl.exe`, GitHub 다운로드 연결이 필요합니다. CLI를 두 번 빌드하고 그 사이에 현재 소스의 예제 세 개를 실행합니다.

```powershell
cargo +1.100.1-x86_64-pc-windows-gnu xtask plugin --zip
```

### Windows 툴체인 선택

**여러 작업자가 함께 쓰는 PC에서는** `rustup toolchain install`, `rustup update`, `rustup component add`, `rustup target add`, `rustup default`를 실행하지 않습니다. 필요한 툴체인이나 구성 요소가 없으면 작업을 멈추고 PC 관리자에게 알립니다. 개인 PC에서도 필요한 툴체인이 없을 때만 한 번 설치합니다.

개인 PC에 [rustup](https://rustup.rs/)이 없다면 먼저 설치합니다. 일반 빌드와 시험에는 Windows GNU stable을 사용합니다. 서식 검사에는 `rustfmt`, 린트에는 `clippy`가 필요합니다. `rustup toolchain list`로 설치 목록을 확인합니다. 목록에 `stable-x86_64-pc-windows-gnu`가 있으면 현재 PowerShell 세션에서 선택만 하고 버전을 확인합니다.

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
rustc --version
```

개인 PC의 설치 목록에 위 툴체인이 없을 때만 다음 명령을 한 번 실행한 뒤 위의 선택과 버전 확인 단계로 돌아갑니다.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal --component rustfmt,clippy
```

### `link.exe`를 찾을 수 없을 때

빌드가 `link.exe`를 찾을 수 없다는 오류로 실패하면 [Windows GNU 툴체인을 선택](#windows-툴체인-선택)한 세션에서 `cargo xtask plugin`을 다시 실행합니다. 이 툴체인으로 만든 설치 폴더를 Litzio Desktop에 등록해 코어 응답을 확인했습니다.

### 업데이트하기

플러그인 SDK 0.65.0보다 낮은 Litzio를 쓰고 있다면 **업데이트**를 누르기 전에 Litzio부터 올립니다.

1. 폴더로 추가했다면 처음 추가한 폴더의 내용을 새 버전으로 바꿉니다. 공식 배포처에서 설치했다면 2번으로 갑니다.
   - ZIP으로 설치했다면 직접 넣은 파일을 먼저 옮기고 폴더를 비웁니다. 같은 폴더에 새 ZIP을 풀어 `litzio-plugin.json`이 바로 들어 있게 합니다.
   - 소스에서 빌드했다면 저장소 폴더에서 아래 순서로 실행합니다. 빌드는 이전 파일을 지우지 않으므로 설치 폴더를 먼저 지웁니다.

     ```powershell
     git pull
     Remove-Item -Recurse target/plugin/litzsim
     cargo xtask plugin
     ```

2. 작업 막대에서 **플러그인**을 누르고, **설치됨**에서 **LitzSim**을 고릅니다. 상세 탭에서 **더 보기 → 이 플러그인의 업데이트 확인**을 누릅니다.
3. **0.21.0 버전으로 업데이트**처럼 새 버전이 적힌 단추나 **업데이트**가 나타나면 누릅니다.

처음 추가한 폴더가 없거나 다른 폴더로 바꾸려면 상세 탭에서 LitzSim을 끄고 [ZIP 설치 순서](#releases의-zip으로-설치하기)의 2번부터 새 폴더를 추가합니다.

이전 Litzio에서 폴더 설치본을 업데이트한 뒤 예제나 회로가 열리지 않으면, Litzio부터 올린 뒤 위 순서로 업데이트하거나 폴더를 다시 추가합니다.

## CLI 빌드와 빠른 시작

Windows에서는 [툴체인을 선택](#windows-툴체인-선택)한 뒤 Rust 1.89 이상에서 `cargo build --release`로 CLI를 빌드합니다. PowerShell 7에서 저장소 루트를 열고 아래 두 함수를 먼저 정의하세요. `New-LitzSimCopy`는 새 폴더에만 회로를 복사합니다. `Invoke-LitzSim`은 CLI 종료 코드가 0이고 JSON의 `ok`가 `true`일 때만 결과를 돌려줍니다. 오류가 나면 다음 블록을 실행하기 전에 원인을 확인하세요.

```powershell
$cli = (Resolve-Path .\target\release\litzsim.exe -ErrorAction Stop).Path
function New-LitzSimCopy($source, $folder, $name) {
    $ErrorActionPreference = 'Stop'
    $original = Get-Item -LiteralPath $source
    $work = (New-Item -ItemType Directory -Path $folder).FullName
    $original.CopyTo("$work/$name")
}

function Invoke-LitzSim {
    $ErrorActionPreference = 'Stop'
    $raw = & $cli @args
    if ($LASTEXITCODE -ne 0) { throw "litzsim $($args[0]) ($LASTEXITCODE) $raw" }
    $result = $raw | ConvertFrom-Json
    if ($result.ok -isnot [bool] -or !$result.ok) { throw "litzsim $($args[0]) $raw" }
    $result
}
```

다음 블록을 한 번에 실행하면 새 폴더에 벅 회로와 백업을 복사하고, 편집한 뒤 백업으로 되돌립니다. `buck-work`가 이미 있으면 복사 전에 멈춥니다. 다시 실습할 때는 폴더 이름을 바꾸세요.

```powershell
& {
    $ErrorActionPreference = 'Stop'
    $file = New-LitzSimCopy examples/buck.litzsim buck-work buck.litzsim
    $work = $file.DirectoryName
    $backup = $file.CopyTo("$work/previous.litzsim")
    $ops = '[{"op":"mirror","id":"Q1","axis":"horizontal"},{"op":"setParameter","id":"R1","key":"resistance_ohm","value":47}]'
    New-Item -ItemType File "$work/ops.json" -Value $ops | Out-Null
    $before = Invoke-LitzSim inspect $file.FullName --json --only revision
    $edited = Invoke-LitzSim apply $file.FullName --expect $before.revision --ops "$work/ops.json" --only receipt
    $receipt = $edited.receipt
    Invoke-LitzSim undo $file.FullName --expect $receipt.afterRevision --before $receipt.beforeRevision --previous $backup.FullName
    Invoke-LitzSim layout $file.FullName --json
}
```

[개루프 벅의 끝 상태를 초기값으로 적용](docs/guide/cli.md#실행-끝-상태를-초기값으로-적용하기)하려면 `start`로 실행한 뒤 `apply-end-state`로 전류와 전압을 확인하세요. 한 번에 적용하고 한 번에 되돌릴 수 있습니다.

[벅 평균 사본](docs/guide/cli.md#벅-평균-사본)을 만들려면 `& $cli average-buck examples/buck.litzsim mean.litzsim`을 실행합니다. 과도 응답을 검토하기 전에 `comparison`과 `warnings`를 확인하세요.

[회로도를 SVG로 저장](docs/guide/cli.md#회로도를-svg로-저장하기)하려면 `& $cli schematic examples/rc.litzsim rc.svg`를 실행합니다. 기존 `rc.svg`는 덮어씁니다.

### RC 실행과 측정

주기 사건을 예약하는 블록은 주파수(Hz)와 종료 시각(s)을 곱한 값이 10억을 넘으면 [실행 전에 거절합니다](docs/guide/cli.md#cli로-회로-해석하기).

다이오드가 켜지기 직전의 순방향 전압이 허용폭을 넘으면 켜지는 시각을 다시 찾습니다. 시각을 좁혀도 초과가 남으면 해석을 멈추고 [접합 소자와 시각](docs/guide/cli.md#다이오드가-켜지는-시각)을 알립니다.

첫 표본을 해석하거나 돌입 전류를 측정할 때는 [시작 시각의 전압과 전류](docs/guide/cli.md#시작-시각의-전압과-전류)를 참고하세요.

위의 `$cli`와 두 함수를 준비하고 저장소 루트에서 다음 블록을 한 번에 실행하세요. `rc-work`가 이미 있으면 복사 전에 멈춥니다. 다시 실습할 때는 새 폴더 이름을 쓰세요.

```powershell
& {
    $file = New-LitzSimCopy examples/rc.litzsim rc-work rc.litzsim
    $work = $file.DirectoryName
    $result = Invoke-LitzSim run $file.FullName "$work/rc.litzwave"
    Invoke-LitzSim measure $result.waveFile --channel VC_V --from 0 --to 0.005
}
```

위 `measure` 명령에 `--frequency-hz 1000`을 붙이면 5 ms 동안의 1 kHz 복소 성분을 읽습니다. [주파수 성분과 두 신호의 비](docs/guide/runs.md#주파수-성분과-두-신호의-비)에서 측정 구간과 채널 순서를 확인합니다.

[파형을 SVG로 저장](docs/guide/cli.md#파형을-svg로-저장하기)하려면 블록 안의 `measure` 다음 줄에 `Invoke-LitzSim plot $result.waveFile "$work/rc-wave.svg" --panel VC_V`를 추가하고 새 폴더 이름으로 실행하세요.

회로 위 [계단 응답](docs/guide/editor.md#계단-응답)을 눌러 응답 탭을 열고 상수·계단 지령이나 저항 부하를 바꿔 보세요. AC 스윕 없이도 보상기 조정 전후의 출력 파형과 오버슈트·정착 시간을 비교하고 선택한 값을 회로에 적용할 수 있습니다. 응답 탭의 보드선도·계단 응답·PI 응답 지도에서는 휠로 확대하고 끌어서 이동합니다. 계단 응답은 처음에 정착 시간에 맞춰 계단 전후를 함께 보여 줍니다.

[CLI의 `tuning-map`](docs/guide/cli.md#pi-응답-지도)으로 PI를 지정하면 원본을 유지한 채 AC 스윕 한 번으로 교차 주파수와 위상 여유별 실제 스위칭 계단 응답을 비교합니다. 이중 루프 벅의 안쪽 PI는 원래 회로에서 측정한 전류 지령을 사용합니다.
[0 dB 교차 판정](docs/guide/cli.md#ac-스윕)은 실측과 보상기 조정에 공통으로 적용하며, 스윕 양 끝과 단일 측정점에서도 반올림 범위 안의 교차를 한 번만 셉니다.

[CLI의 `ac-target`](docs/guide/cli.md#ac-스윕-대상과-실행-사본)으로 PI나 신호선을 고르면 해석 전에 주입 위치와 분자·분모 채널을 확인하고 원본을 유지한 채 주입과 기록을 켠 실행 사본을 만들 수 있습니다.

CLI에서 `ac-sweep examples/buck-ac-sweep.litzsim --block PI --points 21`로 한 번 실행하면 [저장된 응답 전환](docs/guide/cli.md#한-번-측정하고-응답-바꾸기)으로 루프 이득, 전력단, 보상기를 다시 계산해 볼 수 있습니다. PWM 고정 위치에서 전류를 읽는 단일 PI 루프에서는 [직접 입력의 표본 리플 보정](docs/guide/runs.md#고정-위치의-표본-리플-기록)을 지원합니다. 목표 계산은 기존 방식을 사용합니다. 회로에 주입 블록이 없어도 PI를 골라 측정한 루프 이득으로 [보상기 조정](docs/guide/cli.md#보상기-조정)을 이어갈 수 있습니다.

왼쪽 AC 스윕 목록에서 PI에 포인터를 올리면 주입 위치와 신호가 도는 길을 미리 보고 측정 조건을 정할 수 있습니다. 폐루프 벅의 PI를 우클릭해 [AC 스윕](docs/guide/editor.md#ac-스윕과-보드선도)을 고르면 바로 측정을 시작하고, 응답 탭의 같은 측정에서 루프 이득·전력단·보상기의 보드선도를 바꿔 볼 수 있습니다. [CLI에서도 응답을 전환](docs/guide/cli.md#한-번-측정하고-응답-바꾸기)할 수 있습니다. 기동을 한 번 마친 뒤 고주파부터 측정하고, 두 가지 주입 크기와 두 관측 구간을 비교합니다. 교차점은 별도로 확인합니다. 보드선도의 [보상기 조정](docs/guide/editor.md#보상기-조정) 줄이나 [CLI](docs/guide/cli.md#보상기-조정)에서 값을 고쳐 예상 여유를 보고, 회로에 적용한 뒤 다시 측정할 수 있습니다.

원본 회로를 그대로 두고 여러 입력 전압에서 출력 평균과 기울기를 비교하려면 [운전점 일괄 실행](docs/guide/cli.md#운전점-일괄-실행)의 조건 목록과 `batch`를 사용합니다. 기본은 병렬 실행이며 `--jobs 1`을 붙이면 한 조건씩 실행합니다. 화면에서 여러 회로를 함께 실행하면 [동시 계산 한도](docs/guide/runs.md#여러-회로의-동시-계산)를 공유합니다.

같은 기동 뒤 여러 부하로 바꿀 때는 조건 목록에 [`commonUntil_s`](docs/guide/cli.md#공통-구간-뒤-분기-실행)를 넣습니다. 지정한 시각까지 한 번만 계산하고, 고정 저항값을 바꾼 갈래마다 공통 구간을 포함한 파형을 남깁니다.

## 비서에게 저장한 회로 맡기기

Litzio Codex 비서에서 **LitzSim · 회로 편집·해석** 스킬을 선택하고 저장된 `.litzsim` 파일의 경로와 할 일을 전달합니다. 비서는 플러그인과 함께 설치된 CLI로 회로를 읽고 편집·해석·측정합니다. 시험 조건과 결과는 [리치오 비서 CLI 시험](docs/spikes/2026-11-30-assistant-cli-trial.md)에 기록했습니다.

## 저장소 지도

| 폴더 | 역할 |
| --- | --- |
| [crates/litzsim-core](crates/litzsim-core/) | 회로 문서, 편집, 배치, 해석, 파형을 처리하는 공통 Rust 코어 |
| [crates/litzsim](crates/litzsim/) | 공통 코어를 호출하는 CLI와 상주 요청 처리 |
| [plugin](plugin/) | Litzio 플러그인의 회로·파형 화면과 Host 어댑터 |
| [xtask](xtask/) | 플러그인 빌드와 패키징 명령 |
| [examples](examples/) | 예제 회로와 예제 카탈로그 |
| [tests](tests/) | 검증에 쓰는 회로 픽스처 |
| [tools](tools/) | 회귀 검증과 PLECS 대조 도구·모델 |
| [docs](docs/) | 사용 안내, 제품·설계 문서, 검증 기록과 이미지 |
| [scripts/orchestration](scripts/orchestration/) | PR 검증과 병합 대기열 등록 스크립트 |

함수별 위치는 [현재 코드 진입점](docs/README.md#현재-코드-진입점)을 참고합니다.

## 사용 안내

- [화면에서 회로 편집하기](docs/guide/editor.md)
- [화면에서 파형 보기](docs/guide/waveform.md) · [그래프 하나 또는 전체를 PNG로 복사하기](docs/guide/waveform.md#그래프를-그림으로-복사하기)
- [CLI로 회로 편집·해석하기](docs/guide/cli.md)
- [제어 신호와 제어 블록](docs/guide/control.md)
- [디지털 PWM](docs/guide/digital-pwm.md)
- [백그라운드 실행과 파형 조회](docs/guide/runs.md)
- [LitzSim 파일 형식](docs/guide/file-format.md)

## 기본 예제

플러그인 패키지에는 [개루프 벅 컨버터](examples/buck.litzsim)와 [폐루프(이중루프) 벅 컨버터](examples/buck-dual-loop.litzsim)가 항상 포함됩니다. 제어 라이브러리와 빠른 삽입에서 캐리어와 비교기를 검색할 수 있습니다. 두 아날로그 예제도 플러그인의 예제 카드에서 열 수 있습니다.

- [아날로그 개루프 벅](examples/buck-analog-open-loop.litzsim)은 100 kHz 상승 톱니파와 5/12 상수 지령을 비교해 NMOS를 구동합니다. `litzsim run examples/buck-analog-open-loop.litzsim buck-analog-open-loop.litzwave`로 실행하고 `CAR1_out`, `CMD_out`, `CMP1_out`, `VC_V`, `L1_A`를 확인할 수 있습니다.
- [아날로그 PI 폐루프 벅](examples/buck-analog-pi.litzsim)은 출력 전압 센서를 합산 블록에 직결하고, PI 출력으로 비교기를 구동해 5 V를 추종합니다. 10 ms에 5 Ω이 병렬 연결됩니다. `litzsim run examples/buck-analog-pi.litzsim buck-analog-pi.litzwave`로 실행하고 `VC_V`와 `L1_A`에서 부하 계단 응답을 확인할 수 있습니다. 예제는 인덕터 전류 0 A에서 시작합니다. [PLECS 비교 기록](docs/reviews/plecs-comparison.md)을 재현하려면 `L1`의 초기 전류를 1.85 A로 지정하세요.

- [2상 인터리브드 토템폴 PFC](examples/pfc.litzsim)는 링크 전압 PI 출력과 계통 전압을 곱해 두 상의 전류 지령을 만듭니다. 40 ms에 부하를 50%에서 100%로 올립니다. `Lphase`로 두 상의 인덕턴스를, `fsw`로 두 캐리어의 주파수를 함께 바꾸고 링크 전압과 상전류를 비교해 보세요. [전류·전압 제어 검증 기록](docs/reviews/totem-pole-current-control.md)
- [PFC 서브회로](examples/pfc-stage.litzsim)는 제어부를 안쪽 정의에 둡니다. [CLLC 서브회로](examples/cllc-stage.litzsim)는 별도 DC 전원에서 배터리를 충전합니다. [PFC–CLLC 시스템](examples/pfc-cllc-system.litzsim)은 두 정의를 가져와 DC 링크 커패시터로 연결하고 처음 2 ms를 해석합니다. 정상상태를 확인하려면 해석 종료 시각을 늘리세요. [서브회로 만들기·파일로 저장·가져오기](docs/guide/cli.md#서브회로-조회와-편집)
- PFC–CLLC 시스템 예제에서 한 단계를 비활성으로 두고 대체 전원이나 부하를 켜 나머지 단계를 해석할 수 있습니다. 지원되는 제어 블록은 입력을 출력에 직접 연결해 통과시킬 수 있습니다. [CLI에서 소자 비활성과 통과](docs/guide/cli.md#소자-비활성과-통과)

[나눗셈 예제](examples/divide.litzsim)에서는 50 µs에 분모가 0이 될 때의 출력과 [실행 경고](docs/guide/runs.md)를 확인할 수 있습니다.

같은 시각에 기록된 전류가 1,000배 넘게 뛰면 실행이 끝난 뒤 [전류 급증 경고](docs/guide/cli.md#전류-급증-경고)에서 소자와 두 값을 확인하세요. 이 행이 평균과 RMS를 크게 바꿀 수 있습니다.

[단일단 OBC](examples/obc-single-stage.litzsim)는 직류 링크 없이 계통에서 배터리로 전력을 전달합니다. [파형 읽기와 전류 제어](docs/guide/obc-single-stage.md)에서 계통 전류와 충전 전류를 비교해 보세요.

[기초 블록 변조 예제](examples/obc-single-stage-primitive.litzsim)에서는 같은 회로의 게이트를 적분기와 비교기로 만듭니다. [위상 지령을 한 주기 동안 유지하는 이유](docs/guide/obc-single-stage-primitive.md)를 파형으로 확인해 보세요.

시작 화면의 [예제 36개](examples/catalog.json) 중 [개루프 벅](examples/buck.litzsim)에서 입력 전압 `Vin`과 목표 출력 전압 `Vout`을 바꾸고 PWM 듀티를 확인하세요. [불연속 도통 부스트](examples/boost-dcm.litzsim)에서는 듀티 `D`와 부하 저항 `Rload`를 바꿔 보세요. [사양 변수로 예제 조정하기](docs/guide/cli.md#사양-변수로-예제-조정하기)에서 부스트의 정상상태 출력 계산법과 PFC·CLLLC 설정을 확인할 수 있습니다. [동기 벅](examples/synchronous-buck.litzsim)에서는 두 게이트가 모두 꺼진 동안에도 하측 스위치로 흐르는 전류를, [2상 인터리브 벅](examples/interleaved-buck.litzsim)에서는 두 상의 전류를 더하면 줄어드는 리플을 확인할 수 있습니다. [다이오드 브리지](examples/diode-bridge.litzsim)에서는 50 Hz 입력과 저항 부하의 100 Hz 정류 전압을 비교해 보세요.

[벅 예제](examples/buck.litzsim)에서 D1을 더블클릭하면 속성 팝업에서 [도통 저항과 순방향 전압](docs/guide/file-format.md#mosfet과-다이오드)을 설정할 수 있습니다. 순방향 전압의 기본값은 0 V입니다.

시작 화면의 **예제**에서 분류 제목을 누르면 해당 분류의 카드를 접거나 펼칠 수 있습니다. 검색하면 접어 둔 분류의 예제도 찾을 수 있습니다.

카드를 클릭하거나 카드에 초점을 두고 `Enter`를 누릅니다. 저장할 위치와 이름을 정하면 사본이 새 회로 탭에서 열립니다. 실행 결과는 사본 옆의 [회로별 폴더](docs/guide/runs.md)에 생성됩니다. 예를 들어 `buck.litzsim`의 결과는 `runs/buck/`에 모입니다. [시작 화면과 회로 편집](docs/guide/editor.md#시작-화면)

[변압기 부하와 등록 CLLC 예제](docs/guide/cli.md#변압기-부하와-등록-cllc-예제)

[제품 목적](docs/purpose.md) · [문서 색인](docs/README.md) · [에이전트 작업 안내](AGENTS.md)
