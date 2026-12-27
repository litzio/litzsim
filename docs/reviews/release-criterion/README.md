# 해석기 회귀 검증

해석기·소자 모델을 바꿀 때는 기본 커널(유한 저항 f64)을 사용한다. 비교한 기준 SHA와 미검증 범위는 PR 본문에 남긴다.

시각이 전진하는지, 수치가 상한을 넘지 않는지는 변환 전 범위와 실제 적용값을 모두 확인해 판단한다.

## 예제 관측량

저장소 루트에서 실행한다.

```powershell
cargo test -p litzsim-core-tests --release --test suite finite_switch::default_kernel_finishes_every_example -- --exact
```

예전 벅·동기 벅·2상 인터리브 벅·다이오드 브리지의 측정값을 재현할 때는 [고정 회로](../../../tests/fixtures/solver/)에서 같은 이름의 파일을 사용한다. [부하 스윕 시안](../../spikes/2026-12-14-sweep-mockups.md)의 `batch` 명령에는 [10 kHz 벅](../../../tests/fixtures/solver/buck.litzsim) 사본을 쓴다.

시험은 `examples/`와 `tests/fixtures/solver/` 아래 모든 `.litzsim` 파일에서 마지막 행이 요청 종료 시각에 도달했는지 확인한다. 채널별 전체 구간의 시간 가중 평균·RMS·최솟값·최댓값을 기준값과 비교한다. 기준 채널의 최대 절댓값과 RMS 중 큰 값의 10⁻⁶배와 절대 허용오차 10⁻⁹ 중 큰 쪽을 적용한다. 행 수는 빌드에 따라 달라질 수 있다. [#532](https://github.com/litzio/litzsim/issues/532)

기준값을 의도적으로 갱신할 때는 `LITZSIM_UPDATE_EXAMPLE_OBSERVABLES`를 `1`로 설정한 뒤 같은 Release 시험을 실행하고 환경 변수를 해제한다. [기준값 파일](../../../crates/litzsim-core/tests/example_observables/baseline.json)이 바뀌면 PR 본문에 예제·채널별 변화의 크기와 이전 허용 한도 초과량, 변경 이유를 적고 독립 자료로 확인한 범위를 구분한다.

## 기록한 PSIM 결과와 자동 대조

```powershell
cargo test -p litzsim-core-tests --release --test suite psim_reference::
```

[시험](../../../crates/litzsim-core/tests/psim_reference.rs)은 PSIM을 실행하지 않고 [PSIM 2026.1 고정 자료](../../../crates/litzsim-core/tests/psim_reference/reference.json)와 비교한다. 예제 갱신 환경 변수는 이 자료에 적용되지 않는다. 회로별로 해석 간격과 종료 시각을 확인하고 평균·RMS·절대 피크 차이 1%, 리플 차이 5%를 적용한다. PSIM 평균의 절댓값이 PSIM RMS의 1% 미만이면 평균 차이를 PSIM RMS로 나눈다.

- [11 kW CLLC 개루프](../../spikes/2026-12-08-psim-cllc-reference.md#정상-구간)는 표의 PSIM 열을 쓴다. 2.8–3 ms의 양 끝은 구간 안쪽 값, 내부 전환은 좌우 값을 모두 쓴다. 원래 시간축에서 값과 제곱값을 각각 사다리꼴로 적분한다.
- [Vf 반파·브리지·DCM 부스트](../../spikes/2026-12-12-diode-vf-psim.md#조건과-판정)는 [대조 스크립트](../../../tools/verify/psim/diode_vf.py)의 기본 간격 h와 소자 자체의 Vf를 쓴다. #880에서 같은 생성기로 만든 회로를 PsimCmd로 다시 실행해 채널별 원값을 기록했다. 첫 격자 h부터 종료까지 각 시각의 오른쪽 표본 하나로 평균과 RMS를 구한다.

## 결과와 PSIM 대조

결과가 바뀌면 대표 회로에서 같은 회로·제어·초기조건과 해석 설정으로 수정 전후를 실행한다. 비교 전에는 허용한 변경을 제외하고 이 조건과 실제 적용 해석 간격, 필수 키·행·열의 집합이 일치하는지 확인한다. 같은 채널과 구간의 평균·RMS·피크·리플을 비교한다. 리플은 최댓값과 최솟값의 차이다. [CLI 실행·측정 안내](../../guide/cli.md)

기존 PSIM 대조에 영향이 있으면 같은 조건에서 다시 대조한다. PSIM 2026.1 사용자가 받아들일 결과인지 완주, 눈에 보이는 수치 진동, 평균·RMS·피크 차이 1% 이내, 리플 차이 5% 이내로 점검한다. 차이가 나면 물리 기준으로 판단하고 근거를 검증 기록에 남긴다. PLECS는 보조 자료로 둔다. [제품 정확도 기준](../../purpose.md#정확도와-속도) · [CLLC 개루프·전류 폐루프](../../spikes/2026-12-08-psim-cllc-reference.md) · [CLLC EDF](../../spikes/2026-12-08-psim-cllc-edf.md) · [PSIM 대조 도구](../../../tools/verify/psim/)

## 실행시간

[140 ms PFC](../../../examples/pfc.litzsim)와 변경의 영향을 받는 회로 등 대표 회로 몇 개를 골라 같은 PC에서 수정 전후 Release 실행시간을 잰다. CPU와 빌드 조건, 해석 간격·적분법·기록 설정, 측정에 포함한 범위(해석만인지 파일 읽기·파형 쓰기도 포함하는지)를 적는다. 공유 PC에서는 다른 빌드나 측정과 겹치지 않게 한다.

정확 커널용 `main_baseline.py`·`byte_diff.py`의 바이트·전환 추적 대조와 L1 감사, `bench_4pt.py`는 [#522](https://github.com/litzio/litzsim/issues/522)에서 정확 커널과 함께 지웠다. 보관 가지 `archive/exact-kernel`에 있다.
