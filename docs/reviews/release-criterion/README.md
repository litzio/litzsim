# 해석기 회귀 검증

저장소 루트에서 Python 3.12 이상, NumPy와 Rust Release 도구 체인으로 실행한다. 비용 측정은 단일 프로세서 그룹의 Windows에서 실행한다. 같은 도구 체인으로 기준과 변경본을 빌드하고, 공유 PC에서는 다른 빌드와 CPU 측정이 끝난 뒤 비용 측정을 시작한다.

```powershell
$scripts = 'tools/verify/release-criterion'
$traceMain = python "$scripts/main_baseline.py" --main origin/main --trace
New-Item -ItemType Directory -Path target/trace-head
git archive --format=tar --output=target/trace-head.tar HEAD
tar -xf target/trace-head.tar -C target/trace-head
python tools/verify/plecs/prepare_cli.py target/trace-head
cargo build --release --locked -p litzsim --manifest-path target/trace-head/Cargo.toml --target-dir target/trace-build
python "$scripts/byte_diff.py" --trace --baseline "$traceMain" --head target/trace-build/release/litzsim.exe --report target/trace-diff.json

$main = python "$scripts/main_baseline.py" --main origin/main
cargo build --release --locked -p litzsim
$head = 'target/release/litzsim.exe'
python "$scripts/bench_4pt.py" --baseline "$main" --head $head --cpu 9 --report target/bench-4pt.json
```

GNU 도구 체인을 쓰는 PC에서는 NumPy가 설치된 Python을 먼저 확인한다. 링커 디렉터리를 PATH 앞에 추가할 때 그 디렉터리에 다른 Python이 들어 있으면, 기존 Python의 경로를 `(Get-Command python.exe).Source`로 보관한 뒤 해당 실행 파일을 사용한다. 해당 링커를 PATH에 넣고 `RUSTUP_TOOLCHAIN`을 지정한다. `main_baseline.py --toolchain <이름>`으로 기준 빌드의 Rust 도구 체인을 명시할 수도 있다. `--cpu`에는 그 PC의 논리 CPU 번호를 지정한다. 생략하면 현재 프로세스에 허용된 번호 중 가장 큰 번호를 쓴다.

## 기준 캐시

`main_baseline`은 지정한 커밋을 `git archive`로 꺼내 그 커밋의 입력으로 Release CLI와 기준 결과를 만든다. 키에는 실제 빌드할 아카이브 디렉터리에서 실행한 `rustc -Vv`와 `cargo -V`, main SHA, 빌드 대상, `Cargo.lock`, 입력 목록과 요약 코드, Cargo 설정과 빌드 관련 환경 변수의 해시가 들어간다. 기본 위치는 `%LOCALAPPDATA%/LitzSim/main-baseline`이다. `LITZSIM_BASELINE_CACHE`로 LitzSim worktree 밖의 다른 위치를 지정할 수 있다. `--cache-only`는 캐시가 없으면 빌드 없이 오류를 반환한다.

완성된 CLI와 회귀 요약을 잠금 아래 한 번에 게시한다. 30일 동안 쓰지 않은 키와 오래된 미완성 스테이징 디렉터리는 다음 캐시 조회 시 정리한다. stdout은 기준 디렉터리, stderr는 hit/miss 및 소요 시간을 출력한다. `byte_diff`와 `bench_4pt`의 `--baseline-cli`에 Release CLI를 직접 넘길 수도 있다.

## 파형·감사 대조

`byte_diff`는 등록 12점과 `examples/` 바로 아래 예제에서 후진 오일러와 사다리꼴을 각각 명시한다. 실행 건수는 입력 목록에서 센다. main `de4b174`에서는 변압기 단품을 포함한 v7 예제 22개로 총 68건이다. `examples/reference/cllc.litzsim`은 [별도 등록 CLLC 검증](../../spikes/2026-12-04-ideal-transformer.md)에서 다룬다. 140 ms PFC는 원본 예제로 포함한다. JSON에는 입력별·전체 해시, 최초 파형 차이(1부터 세는 행 번호, 양쪽 시각·채널·값), 실행 시간과 사이클을 제외한 감사, 작업 계수 차이를 남긴다. L1 감사에서 위반·미측정·미확정·미해결·음의 정류 여유·저장량 점프를 확인하고 최대 η를 기록한다. 허용 기준은 η ≤ 10⁻¹²이다. 등록한 제어 전용 예제(제어 신호, 네트 라벨, 클라크·파크)에 한해 전기 행 미측정을 기록하고 허용한다. 차이 또는 L1 실패 시 종료 상태는 1이다.

표적 재현에는 `--cases ex-rc`처럼 케이스를 고른다. 바꾼 회로 사본 또는 지원 파일 규격이 다른 양쪽 입력은 `--head-input ex-rc=경로`와 `--baseline-input ex-rc=경로`로 지정한다. 두 입력의 해시를 각각 남기며 기준 입력 해시가 캐시와 다르면 기준 CLI로 다시 실행한다. 의도한 파형 차이의 관측량 한도나 PLECS L3는 [기존 비교 도구](../plecs-comparison.md#재현)로 확인한다.

구간 인증에 실패한 변경본은 관련 소자 ID와 시각을 담은 `insufficientPrecision`으로 실행을 중단한다. 등록 비교에서는 이 진단도 완주 실패로 본다.

해석기 PR의 필수 합격 근거에는 위처럼 양쪽 [계측 빌드](../../../tools/verify/plecs/prepare_cli.py)의 전환·게이트 추적을 포함하고, JSON의 `traceEnabled: true`를 확인한다. `byte_diff`는 기본으로 추적을 요구한다. `--wave-only`는 `--cases`로 고른 입력의 파형·감사 진단에 사용한다. 기본 전체 대조는 main의 입력 목록을 별도로 읽어 누락이나 변경을 확인한다. 완주 여부는 파형 파일 마지막 행의 시각과 요청 종료 시각을 대조해 판정한다.

## 기본 커널의 예제 관측량

`default_kernel_finishes_every_example`은 `examples/` 하위의 모든 `.litzsim` 파일을 기본 커널로 한 번씩 실행한다. 마지막 행의 시각은 요청한 종료 시각과 기준값에 정확히 일치해야 한다. 기록 채널마다 전체 구간의 시간 가중 평균·RMS와 최솟값·최댓값을 비교한다. 리플은 최댓값과 최솟값의 차이로 읽을 수 있다. 각 통계에는 기준 채널의 최대 절댓값과 RMS 중 큰 값의 10⁻⁶배와 절대 허용오차 10⁻⁹ 중 큰 쪽을 적용한다. 절대 허용오차는 이론상 0인 채널에서 빌드마다 달라지는 반올림 잡음을 허용한다. 행 수는 같은 시각에 기록되는 행의 수가 빌드에 따라 달라져 비교에서 제외한다. [이슈 #532](https://github.com/litzio/litzsim/issues/532)

이 기준값은 기본 커널의 결과 변화를 검출하는 데 쓰며, PSIM 정확도 기준은 [제품 목적](../../purpose.md#정확도와-속도)에 있다.

기준값을 의도적으로 갱신할 때 저장소 루트에서 실행한다.

```powershell
$env:LITZSIM_UPDATE_EXAMPLE_OBSERVABLES = '1'
try {
    cargo test -p litzsim-core --release --test finite_switch default_kernel_finishes_every_example -- --exact
} finally {
    Remove-Item Env:LITZSIM_UPDATE_EXAMPLE_OBSERVABLES
}
```

이 명령은 [기준값 파일](../../../crates/litzsim-core/tests/example_observables/baseline.json)을 다시 쓴다. 변경한 예제·채널, 변화의 크기와 이유를 PR 본문에 기록한다.

## 비용 측정

`bench_4pt`는 커패시터 브리지 10 µs, 경부하 PI 벅, 140 ms PFC, 동기 벅을 두 적분법에서 측정한다. 이정표에서는 `--cases all`로 등록 13점·같은 예제 목록·커패시터 브리지 40 µs를 측정한다(`de4b174`에서 36점). `--method trapezoidal` 또는 `--method backwardEuler`로 한 방법을 선택할 수 있다.

논리 CPU 하나에서 감사 끈 CLI를 예열한 뒤 시작 순서를 바꿔 교대한다. 양쪽에서 같은 입력·출력 경로를 쓰고 이전 파형은 계측 전에 지운다. 자기 대조에서는 `--baseline-cli`와 `--head`에 같은 Release CLI 경로를 준다. 한 쌍에서 양쪽 CPU 누계가 각각 0.5초 이상이 될 때까지 최대 128회씩 같은 횟수로 실행한다. 사용자+커널 CPU와 벽시계에는 CLI 시작, 입력 읽기, 해석, 파형 쓰기, JSON 응답과 종료를 포함한다. 측정 밖에서 감사 켠 실행으로 작업 계수를 읽는다.

해석 프로세스를 제외한 동시 부하가 시스템 전체 5개 또는 고정 논리 CPU 0.20개 상당을 넘으면 해당 쌍을 버린다. 케이스별 유효 쌍 5개와 재시도 최대 5회를 적용한다. 부족하면 버린 쌍을 포함한 기록과 함께 `inconclusive`를 출력하고 종료 상태는 2다. 유효 쌍이 모이면 우선 CPU 중앙값이 기준 대비 +5% 이내인지 판정한다. 그 밖은 전체 표본 범위가 겹치면 `범위 겹침`, 겹치지 않으면 `초과`로 판정한다. `초과`의 종료 상태는 1이다. 작업 계수가 같고 중앙값이 5% 넘게 변하면 잡음 경고를 붙인다.

기계 전역 잠금의 기본 대기 상한은 120초다. `--lock-wait`로 조정한다. 측정 프로세스가 살아 있는 동안만 유휴 절전을 막는다. Windows Job Object로 강제 종료 시 자식 프로세스 트리를 정리한다. 양쪽에서 일반 Release CLI를 사용한다. 계측 구간이 끝나면 마지막 파형 행을 확인하고, 요청 종료 시각까지 완주한 실행만 표본으로 받아들인다.

## 스크립트 시험

```powershell
python -B -m unittest discover -s tools/verify/release-criterion -p 'test_verification.py'
```
