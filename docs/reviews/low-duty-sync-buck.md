# 저듀티 동기 벅 정류 모드 인증 실패 (#352)

[#352](https://github.com/litzio/litzsim/issues/352)의 원인, 수정, 검증 기록이다. 측정일은 2026-12-07이다.

## 비교 회로와 사전 고정 합격선

회로는 [`compare_inverted.py`](not-gate/compare_inverted.py)의 `triangle-ramp-low`다.

- 등록 동기 벅(48 V, 14.99 µH·초기 0 A, 10 µF·초기 22 V, 120 Ω)에서 고정 PWM을 뺀다. 상측 비교기는 지령(0.1→0.9 램프, 200 µs)과 0–1 삼각파(100 kHz, 위상 0)를 비교한다.
- 하측은 `NOT(CMP_H)`(`not`) 또는 입력을 바꾼 비교기(`swapped`)로 구동한다.
- 해석 간격 0.1 µs, 종료 200 µs, 기본 적분법(사다리꼴), Release CLI.

아래 합격선은 결과를 보기 전에 정했다. [NOT 게이트 검증](not-gate-validation.md#두-비교기-대조)의 0.2→0.8 사례는 PLECS 합격선 없이 두 구성 대조만 기록했다. 그래서 그 관측량(상측 에지 수, 하측 첫 에지, 상보, 끝 `L1_A`·`VC_V`)에 기존 동기 벅 L3의 수치를 적용한다. 수치는 [디지털 PWM 동기 벅 L3](../spikes/2026-12-06-digital-pwm.md)와 [f64 스파이크](../spikes/2026-12-06-f64-kernel-result.md#측정-조건과-미검증-범위)의 창·척도를 따른다.

| 항목 | 합격선 |
| --- | --- |
| 완주 | 두 구성 모두 200 µs 도달. PLECS 세 설정도 완주. |
| 두 구성 대조 | 파형 파일 해시가 같다(#349와 같은 대조). 모든 행에서 상·하측 게이트가 상보다. |
| L1 | `verification.check_l1`(byte_diff와 같은 판정): 위반·미측정·미확정·미해결·음의 정류 여유·저장 점프 0, 최대 η ≤ 10⁻¹². |
| 게이트 에지 | 상측 에지 수·방향이 램프와 삼각파 교차의 해석해 시각표와 같고, 시각 오차 ≤ 1 ps. |
| PLECS 기준 | PLECS 5.0 localhost RPC 1080. 게이트는 같은 해석해 시각표를 C-Script로 낸다([모델](plecs/litzsim_352_low_duty_sync_buck.plecs)). 정밀 20(최대 20 ns·RelTol 10⁻⁷)과 정밀 10(10 ns·10⁻⁸)의 차이가 모든 지표에서 한도의 1/5 이내일 때 정밀 10을 기준으로 쓴다. 제품 설정(RelTol 10⁻³)은 기록만 한다. |
| L3 | `VC_V`·`L1_A` 각각 0–200 µs와 100–200 µs 창의 평균·RMS·절대 피크 1%, 10 µs 주기별 피크 간 리플의 평균 5%, 끝 값 1%. 분모는 `max(|기준값|, 기준 실행 절대 피크의 1%)`. 10 ns 공통 격자로 구적하고 피크·리플에는 사건 양쪽 행을 포함한다. |
| 기록만 | 35 µs 부근 인덕터 전류 상승 영교차 시각(LitzSim 사건 행, PLECS 선형 보간). |

재현:

```powershell
python docs/reviews/plecs/run_low_duty_buck.py --cli target/release/litzsim.exe --work target/low-duty --report target/low-duty.json
```
