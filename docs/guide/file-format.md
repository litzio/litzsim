# LitzSim 파일 형식

회로 파일의 필드와 소자 파라미터, 파형 파일의 저장 형식을 설명합니다.

## 회로 파일

`.litzsim` 파일은 v16만 읽습니다. `parts`, `nets`, `layout`, `bends`, `simulation`을 안정된 순서와 숫자 표기로 저장합니다. 소자 필드 `showName`은 숨긴 소자에만 `false`로 저장합니다. `layout`의 `rotation`은 기존 0/90/180/270° 규약을 따릅니다. 선택 필드 `mirror`는 회전 후 적용할 반전 방향입니다. 양축 반전(`both`)은 180°를 더한 회전으로 정규화하고, 0° 회전과 반전 없음은 해당 필드를 생략합니다. 반전과 회전 후에도 단자 이름, 네트, 계기 극성은 유지합니다.

합산의 `parameters`에는 문자열 `inputs`와 `iconShape`를 저장합니다. 기본 저항값이나 `showName: true`가 명시된 파일은 같은 경로에 저장할 때 그 기본값을 생략합니다. 정규화가 필요 없는 문서를 수정 없이 같은 경로에 저장하면 기존 파일 바이트를 유지합니다.

`idealTransformer`의 `parameters.turnsRatio`는 양수인 유한 무차원 권선비 n입니다. 점 단자는 `p1`과 `p2`이며, 각 권선은 `p1/n1`, `p2/n2` 순서로 전압(점 쪽 − 반대 쪽)과 전류(점 쪽 유입)를 정의합니다. `v₁ = n·v₂`, `i₂ = −n·i₁` 관계를 따릅니다. 점 방향을 반대로 연결할 때는 그 권선의 배선을 교환합니다. 전압과 전류는 기존 전압계와 전류계로 기록합니다.

`voltageProbe`는 단자 `p` 하나와 빈 `parameters` 객체를 사용합니다. 새 소자는 `VP1`처럼 번호를 붙입니다. `inspect`에서 노드 전압계의 `fromPin`은 `p`, `toPin`은 접지 기준을 뜻하는 `null`입니다. 연결과 배치는 다른 소자와 같은 `nets`와 `layout`에 저장합니다.

`label`은 단자 `p` 하나와 비어 있지 않은 한 줄 문자열 `parameters.text`를 사용합니다. 이름은 양끝 공백을 제거한 뒤 유니코드 소문자로 변환해 비교하고 도면에는 입력한 이름을 그대로 표시합니다. 같은 이름으로 배선된 라벨들의 파일 네트는 하나의 해석 연결로 합쳐집니다. 라벨만 있는 연결은 해석 노드를 추가하지 않고 미접속 라벨도 해석을 막지 않습니다. `layout.labelCounts`에는 소자 ID별로 같은 이름의 라벨 수를 담습니다. 같은 이름이 하나뿐이면 `inspect`와 `layout`의 `labelWarnings`에서 `unpairedLabel`을 반환합니다. 하나의 해석 연결에 전기·신호 단자가 섞이거나 신호 출력이 둘 이상이면 오류에서 라벨 글자를 앞에, 소자 ID를 괄호에 표시합니다. 라벨 텍스트는 `setParameter`로 바꾸며 소자 ID는 `rename`으로 바꿉니다. [제어 신호 라벨 예제](../../examples/control-signals-labels.litzsim)는 계단 지령선에 라벨을 사용합니다.

라벨로 이은 회로의 해석 결과는 각 연결을 대표 네트 ID(정렬상 가장 앞선 파일 네트 ID)로 배선한 회로와 비트 단위로 일치합니다. 선을 라벨로 나눠 대표 네트 ID가 바뀌면 노드 순서가 달라져 이름 변경 때와 같은 수준의 반올림 차이가 생길 수 있습니다.

RC·RLC·벅 예제는 [examples](../../examples/)에 있습니다. [노드 전압계 벅 예제](../../examples/buck-probe.litzsim)는 스위칭 노드 `sw`에 `VP1.p`를 연결합니다. 회로 파일에는 revision이나 Undo 기록을 저장하지 않습니다. 저장 중에는 시스템 임시 폴더의 경로별 OS 잠금을 사용합니다. 신규 저장은 하드 링크를 지원하는 파일시스템에서 완성된 파일을 원자적으로 게시합니다. 동일한 회로로 덮어쓰면 기존 바이트와 `diskRevision`을 유지합니다. 저항 기본값이 파일에 명시돼 있으면 저장할 때 그 키를 생략합니다.

Windows에서 저장 경로 해석이나 교체가 접근 거부 또는 공유 위반으로 막히면 각 단계에서 최대 250 ms의 누적 대기 동안 다시 시도합니다. 교체 시도마다 디스크 revision을 확인합니다. 다른 저장이 파일을 바꿨다면 현재 revision을 담은 `diskRevisionConflict`로 중단하며, 공유 경합이 계속되면 실패한 단계와 경로를 담은 `ioError`를 반환합니다.

## 해석 설정

기본 커널의 사다리꼴은 스위치 전환 뒤 적용 해석 간격 하나만큼 후진 오일러로 감쇠합니다. 감쇠 중에는 반스텝 이하로 적분하며 제어 시각은 유지합니다. 자연 전환 직후에 제어 계산이 없는 출력 격자를 건너면 그 격자에 감쇠 끝값을 기록합니다. 이 표본은 제어 계산이나 저장 상태 이력에 쓰지 않습니다. 후진 오일러를 선택하면 전 구간에 적용합니다. [커널 선택](cli.md#기존-정확-커널로-비교하기)은 실행 요청에서 합니다.

`simulation.integrationMethod`를 생략하면 사다리꼴(`"trapezoidal"`)로 해석합니다. 후진 오일러는 `"backwardEuler"`로 지정합니다. 다른 값은 필드 이름이 포함된 오류로 거절합니다. `inspect --json`은 적용되는 값을 `document.simulation.integrationMethod`에 표시합니다. 기존 회로의 적분법을 바꾸려면 `apply`에 `[{"op":"setSimulation","key":"integrationMethod","value":"backwardEuler"}]`를 넘깁니다. 플러그인에서는 소자를 선택하지 않은 상태에서 **해석 설정 → 적분법**으로 바꿉니다.

`timeStep_s`는 요청 해석 간격입니다. 시간 스위치와 전력단을 구동하는 경로의 PWM 에지·로컬 틱·SOC·비교기 교차점에서 스텝을 나눕니다. NMOS 구동 비교기 입력의 가장 짧은 캐리어 주기를 10등분한 간격이 상한입니다. 요청 간격이 상한을 넘으면 상한 이하가 되도록 요청 간격을 등분합니다. `run`과 백그라운드 실행 상태의 `integrationStep`은 `requested_s`, `applied_s`, 축소한 경우 `limitingPartId`와 `reason`을 반환합니다. `outputStep_s`를 생략하면 에지를 포함한 모든 적분 결과를 저장합니다. 요청 해석 간격의 정수배를 지정하면 적용 간격이 줄어도 지정한 시간 격자에 저장합니다. 두 경우 모두 시각 0과 `stopTime_s`의 표본을 포함합니다. 전압계는 p−n, 전류계는 p→n 방향을 사용합니다. 미접속 전기 단자와 지원 범위 밖 모델은 적분 전에 진단합니다.

## 전원과 커패시터

커패시터의 `esr_ohm` 기본값은 1 µΩ입니다. [Simscape Capacitor](https://www.mathworks.com/help/simscape/ref/capacitor.html)와 같이 작은 직렬 저항을 두어 전원에 직결한 커패시터도 해석할 수 있게 합니다. 직류·사인 전압원의 `internalResistance_ohm` 기본값은 0 Ω으로 이상 전원을 유지합니다. 두 파라미터는 0 이상이며, 생략하면 기본값을 적용합니다. 커패시터의 `initialVoltage_V`는 ESR 안쪽의 초기 전압입니다.

사인 전압원의 `phase_deg`는 유한한 도 단위 초기 위상입니다. 생략하면 0°이며, 양수이면 파형이 시간상 앞섭니다. 주파수가 0 Hz이면 초기 전압을 그대로 유지합니다. [3상 계통과 DQ 예제](../../examples/three-phase-dq.litzsim)는 50 Hz, 100 V 피크 전원 세 개와 상별 10 Ω 부하를 전압 센서에 연결해 d축 100 V, q축 0 V를 기록합니다.

사인 전압원의 `thetaOutput` 기본값은 `off`(숨김)이며 파일에 생략할 수 있습니다. `zeroToTwoPi`(0 ~ 2π rad) 또는 `minusPiToPi`(−π ~ π rad)를 선택하면 오른쪽 신호 단자 `theta`에서 `2π · frequency_Hz · t + phase_deg · π / 180`을 각각 [0, 2π), [−π, π)로 래핑해 출력합니다. 회로 변수 수식도 평가된 주파수와 초기 위상을 사용합니다. `theta`는 파크 블록의 같은 이름 단자에 직접 연결할 수 있으며 출력 기록을 켜면 `<소자 ID>_theta`를 rad 단위로 기록합니다. 두 출력 범위 간 전환은 연결을 보존합니다. 숨기려면 먼저 `theta` 연결을 끊습니다.

## 제어 소자

아래 소자는 `.litzsim` v16의 `parts`에 추가할 수 있습니다. 표의 신호 단자는 기존 `nets`에서 `GAIN1.in`처럼 지정합니다. `layout` 응답은 신호 단자에 `signalDirection`(`input` 또는 `output`)을 표시합니다. 한 신호 출력은 여러 입력을 구동할 수 있습니다. 실행하려면 라벨로 이은 연결까지 포함해 각 신호 입력을 구동하는 출력이 하나 있어야 합니다. 파일을 읽거나 배선을 편집할 때 한 네트에 전기 단자와 신호 단자를 섞거나 신호 출력 둘을 연결하면 관련 소자 ID로 오류를 반환합니다. 해석은 구동되지 않은 입력과 대수 루프도 소자 ID로 진단합니다.

| `type` | ID 접두어 | 전기 단자 | 신호 입력 | 신호 출력 | `parameters`와 동작 |
| --- | --- | --- | --- | --- | --- |
| `voltageSensor` | `VS` | `p`, `n` | — | `out` | `gain` × (p−n 전압). 회로에 전류를 흘리지 않습니다. |
| `currentSensor` | `CS` | `p`, `n` | — | `out` | `gain` × (p→n 전류). 측정할 가지에 직렬로 연결합니다. |
| `variableResistor` | `VR` | `p`, `n` | `r` | — | 입력 신호를 저항값(Ω)으로 사용합니다. 파라미터는 비어 있습니다. 편집기의 **수동 소자**에서 배치합니다. |
| `sampler` | `ZOH` | — | `in` | `out` | `soc`에서 값을 잡고 다음 샘플까지 유지합니다. |
| `constant` | `CONST` | — | — | `out` | `value`를 출력합니다. |
| `step` | `STEP` | — | — | `out` | `stepTime_s` 전에는 `before`, 해당 시각부터 `after`를 출력합니다. |
| `ramp` | `RAMP` | — | — | `out` | `startTime_s`부터 0에서 `slope_per_s` 기울기로 변하며 `finalValue`에 도달하면 유지합니다. |
| `sum` | `SUM` | — | `in1`…`inN` | `out` | `inputs` 문자열의 부호를 순서대로 적용해 스칼라를 합산합니다. `iconShape`는 `round` 또는 `rectangular`입니다. |
| `multiply` | `MUL` | — | `a`, `b` | `out` | 두 신호의 곱 a × b를 출력합니다. 파라미터는 비어 있습니다. |
| `sin` | `SIN` | — | `in` | `out` | 라디안 입력의 사인을 출력합니다. |
| `cos` | `COS` | — | `in` | `out` | 라디안 입력의 코사인을 출력합니다. |
| `atan2` | `ATAN2` | — | `y`, `x` | `out` | Rust `f64::atan2(y, x)` 규칙에 따라 −π부터 π까지의 각도를 라디안으로 출력합니다. 기본 기호에서 왼쪽 위는 `y`, 아래는 `x`입니다. |
| `abcToAlphaBeta` | `ABC2AB` | — | `a`, `b`, `c` | `alpha`, `beta`, 선택 `zero` | `zeroSequence`로 영상분 단자를 선택하는 진폭 불변 클라크 변환입니다. |
| `alphaBetaToAbc` | `AB2ABC` | — | `alpha`, `beta`, 선택 `zero` | `a`, `b`, `c` | `zeroSequence`로 영상분 단자를 선택하는 역 클라크 변환입니다. |
| `alphaBetaToDq` | `AB2DQ` | — | `alpha`, `beta`, `theta` | `d`, `q` | 라디안 각도와 `alignment`로 파크 변환합니다. |
| `dqToAlphaBeta` | `DQ2AB` | — | `d`, `q`, `theta` | `alpha`, `beta` | 라디안 각도와 `alignment`로 역 파크 변환합니다. |
| `gain` | `GAIN` | — | `in` | `out` | `gain × in`을 출력합니다. |
| `limiter` | `LIM` | — | `in` | `out` | 입력을 `min` 이상, `max` 이하로 제한합니다. |
| `integrator` | `INT` | — | `in` | `out` | `initialValue`에서 시작해 입력을 적분합니다. `min`, `max`는 적분 상태와 출력에 함께 적용됩니다. |
| `pi` | `PI` | — | `in` | `out` | 비례 이득 `kp`, 적분 이득 `ki`, 적분 상태 초기값 `initialIntegral`, 출력 한계 `min`, `max`를 지정합니다. |
| `transferFunction` | `TF` | — | `in` | `out` | 연속 전달함수입니다. 아래 [전달함수](#전달함수)를 참고합니다. |
| `nmos` | `Q` | `d`, `s` | `g` | — | 게이트 신호 1에서 채널을 닫습니다. 게이트 신호 0에서도 바디 다이오드는 소스→드레인 방향으로 도통할 수 있습니다. |
| `pwm` | `PWM` | — | — | `out` | 양의 `frequency_Hz`, 0보다 크고 1보다 작은 `duty`로 0/1을 출력합니다. |
| `dutyPwm` | `PWM` | — | `duty` | `out` | 양의 `frequency_Hz`를 지정합니다. 주기 시작에 듀티를 반영하며 0/1을 출력합니다. |
| `phaseShiftPwm` | `PSPWM` | — | `frequency` (Hz), `phase` (°) | `gateA`, `gateB`, `gateC`, `gateD` | 두 레그의 50% 상보 PWM입니다. A/B 주기 시작에 지령을 읽어 주파수는 `minFrequency_Hz`(기본 50 kHz)와 `maxFrequency_Hz`(기본 200 kHz) 사이로, 위상은 [−180°, 180°]로 제한합니다. 양의 위상에서 C/D가 A/B보다 늦습니다. `deadTime_s`(기본 0)는 0 이상이며 최고 주파수의 반주기보다 짧아야 합니다. [가변 주파수·위상천이 PWM](control.md#가변-주파수위상천이-pwm)을 참고합니다. |
| `digitalPwm` | `DPWM` | — | `duty` | `gateA`, `gateB` | 대칭 PWM 한 레그입니다. `frequency_Hz`(기본 100 kHz), `socEvent`(`zero`/`prd`), `isrDelay_s`(0 이상 주기 미만), `shadowLoad`(`zero`/`prd`/`both`), `deadTime_s`(0 이상 반주기 미만), `initialDuty`(0–1)를 지정합니다. [디지털 PWM](digital-pwm.md#디지털-pwm)을 참고합니다. |
| `carrier` | `CAR` | — | — | `out` | `waveform`은 삼각파 0 또는 상승 톱니파 1입니다. `frequency_Hz`와 피크 간 진폭 `amplitude_pp`는 양수이고 `offset`은 파형의 중심입니다. `phase_deg`는 [0°, 360°) 범위의 도 단위이며 양수이면 파형이 앞당겨집니다. 기본값은 삼각파, 100 kHz, 진폭 1, 중심 0.5, 위상 0입니다. 플러그인 속성에서 파형을 선택하고 나머지 값을 편집하면 도면 기호에도 선택한 파형이 표시됩니다. |
| `comparator` | `CMP` | — | `plus`, `minus` | `out` | 일반 비교에서 `plus > minus`이면 1을 출력합니다. 사건 경계의 출력은 오른쪽 구간에서 정합니다. 도면에서 두 입력을 +와 −로 표시합니다. |
| `not` | `NOT` | — | `in` | `out` | 입력이 정확히 0(−0 포함)이면 1, 그 밖의 값이면 0을 출력합니다. 파라미터는 비어 있습니다. [NOT 게이트](control.md#not-게이트)를 참고합니다. |

## 변수와 수식

v16 파일의 선택 필드 `variables`에 숫자와 수식 문자열을 정의할 수 있습니다. 예를 들어 `"variables": {"f_c":"1kHz","w_c":"2*pi*f_c"}`를 정의한 뒤 소자의 숫자 파라미터에 `"w_c"`를 입력합니다. 선언 순서는 자유롭고 변수 이름은 대소문자를 구별합니다. `pi`, `s`와 아래 함수 이름(별칭과 대소문자 변형 포함)은 예약어입니다.

수식은 `+ - * / ^ **`와 괄호를 지원합니다. `^`와 `**`는 같은 거듭제곱 연산자입니다. 곱셈은 `2*pi`처럼 명시합니다. 숫자에는 SI 접미사 `p n u m k K M G`와 단위 `Ohm ohm H F V A Hz W`를 순서대로 붙일 수 있습니다. `K`와 `k`는 모두 10³입니다. `12.5kOhm`은 12500, `100uH`는 0.0001이며, 단위 글자는 표기에만 쓰입니다. 그 밖의 접미사나 단위 글자(예: `s`)는 오류입니다.

함수 이름은 대소문자를 구별하지 않습니다. 인자는 쉼표로 구분하고 삼각함수의 각도는 라디안입니다.

| 함수 | 계산 |
| --- | --- |
| `sin(x)`, `cos(x)`, `tan(x)` | 삼각함수 |
| `asin(x)` / `arcsin(x)`, `acos(x)` / `arccos(x)`, `atan(x)` / `arctan(x)` | 역삼각함수 |
| `atan2(y,x)` | 좌표 (x, y)의 각도 |
| `sinh(x)`, `cosh(x)`, `tanh(x)` | 쌍곡함수 |
| `pow(x,y)`, `pwr(x,y)`, `sqr(x)`, `sqrt(x)` | x의 y제곱, 절댓값의 y제곱, 제곱, 제곱근 |
| `hypot(x1,x2,…)` | 인자 제곱합의 제곱근 |
| `exp(x)`, `ln(x)` / `log(x)`, `log10(x)` | 밑 e의 지수, 자연로그, 상용로그 |
| `abs(x)`, `sign(x)` | 절댓값, 부호(−1, 0, 1) |
| `ceil(x)`, `floor(x)` | 올림, 내림 |
| `min(x1,x2,…)`, `max(x1,x2,…)` | 최솟값, 최댓값 |

`hypot`, `min`, `max`는 스칼라 인자 하나 이상을 받으며 인자 개수에 상한을 두지 않습니다. 이 수식은 해석 전에 한 번 계산되며 배열 인자와 시뮬레이션 시간 `t`를 지원하지 않습니다.

전달함수의 계수 배열에도 같은 수식을 넣을 수 있습니다. 또는 두 배열 대신 `"expression":"sin(1)*s/(s+w_c)"`처럼 최대 3차의 분자·분모를 적습니다. s-수식의 함수 인자는 `s`를 포함하지 않는 상수식이어야 합니다. `initialState`는 숫자 배열입니다. 코어는 수식을 평가한 뒤 기존 숫자 형식으로 해석하며, 정의역을 벗어나거나 계산값이 유한하지 않으면 오류의 `path`와 `reason`을 반환합니다. 저장 파일과 `runs/<id>/circuit.litzsim`은 원본 수식을 보존합니다. 같은 실행기의 `run`에 스냅샷을 입력해 이전 파형을 재현할 수 있습니다.

## 전달함수

`transferFunction`의 `numerator`와 `denominator`는 s의 내림차순 계수 배열입니다(예: `s/(s²+ω²)`는 `[1, 0]`과 `[1, 0, ω²]`). 분모는 1–3차(계수 2–4개)이고 최고차항은 0이 아니어야 하며, 분자 차수는 분모 차수 이하입니다. 분자와 분모의 차수가 같으면 입력이 출력에 바로 전달됩니다. 상수 이득은 `gain`을 쓰고, 4차 이상은 여러 블록을 직렬로 잇습니다. 포화가 필요하면 출력 뒤에 `limiter`를 둡니다. 새 블록은 `numerator: [1]`, `denominator: [1e-4, 1]`(시정수 100 µs의 1차 지연)으로 시작합니다.

선택 파라미터 `initialState`는 분모 차수와 같은 길이의 배열이며 생략하면 0입니다. 코어는 분모를 최고차항으로 나눈 `H(s) = d + (cₙ₋₁sⁿ⁻¹ + … + c₀)/(sⁿ + aₙ₋₁sⁿ⁻¹ + … + a₀)`를 가제어 정준형 `x₁' = x₂, …, xₙ' = u − Σaᵢxᵢ₊₁`, `y = Σcᵢxᵢ₊₁ + d·u`로 실현하고, `initialState`는 이 `x₁…xₙ`입니다. 예를 들어 `ki/s`의 초기 상태 `[I₀/ki]`는 `pi`의 `initialIntegral = I₀`와 같습니다.

## 샘플러와 갱신 시계

회로 속성에서 해석 간격, 종료 시각, 선택 저장 간격을 지정합니다. 시계가 없는 제어 블록은 시각 0과 각 수락 스텝에서 계산합니다. 샘플러의 `parameters.soc`는 다음 중 하나입니다.

```json
{"mode":"fixed","frequency_Hz":100000,"phase_deg":0}
{"mode":"pwm","pwm":"PWM1","position":0.5}
{"mode":"onCenter","pwm":"PWM1"}
{"mode":"offCenter","pwm":"PWM1"}
{"mode":"pwmSoc","pwm":"DPWM1"}
```

새 샘플러는 고정 100 kHz, 위상 0입니다. 고정 모드는 `(n+phase_deg/360)/frequency_Hz`에 표본을 잡고 위상은 [0°, 360°)입니다. PWM 동기는 `(n+position)/frequency_Hz`에 표본을 잡으며 위치 범위는 [0, 1]입니다. 위치 1이면 첫 틱이 한 주기 뒤에 발생합니다. 두 중앙 모드는 해당 주기에 적용된 듀티 D를 사용해 켜짐 중앙 D/2와 꺼짐 중앙 (1+D)/2에서 표본을 잡습니다. `pwmSoc`은 `digitalPwm`의 SOC에서 표본을 잡습니다. 첫 SOC 전 출력은 0입니다.

PI·적분기는 샘플러나 시계가 있는 블록의 출력 시계를 상속합니다. 합산·곱셈·이득·리미터의 경로까지 추적하며, 동일한 시계는 한 번만 셉니다. 서로 다른 시계가 만나면 해당 PI·적분기의 `parameters.sampleClock`을 고정 또는 PWM 동기로 설정합니다. PI는 `{"mode":"pwmIsr","pwm":"DPWM1"}`로 디지털 PWM의 ISR에서만 계산할 수 있습니다. 계단과 램프도 같은 속성으로 로컬 틱에서만 갱신되게 할 수 있습니다. `setParameter`에서 `sampleClock`을 `null`로 설정하면 상속 또는 매 스텝 기본값으로 돌아갑니다. 지령 미리보기는 명목 틱을 사용하고 첫 틱 전에는 0을 표시합니다. 매 스텝 지령의 미리보기는 요청 해석 격자를 사용합니다.

## 시간 제어 스위치

`.litzsim` v16의 `parts`에 `timedSwitch`를 추가해 저항 부하를 한 번 연결하거나 분리할 수 있습니다. 두 전기 단자는 `p`, `n`입니다. `parameters.initiallyClosed`는 열림 `0` 또는 닫힘 `1`이고, `parameters.switchTime_s`는 상태를 반전할 시각(초, 0 이상)입니다. `add` 연산의 초기값은 열림과 1 ms입니다. 열려 있을 때 전류는 0이고, 닫혀 있을 때 단자 간 전압은 0입니다. 시각 0에서 전환하면 전환한 상태로 초기 해를 구합니다. 실행 구간보다 뒤에 전환을 지정하면 초기 상태로 실행합니다.

## 기록 필드

각 소자의 선택 필드 `record`에는 켜진 항목만 저장합니다(예: `{"current":true}`). `voltage`, `current`, `output`은 기본값이 `false`이며 모두 꺼져 있으면 `record`를 생략합니다.

`setRecording`에서 `quantity: "output"`을 켜면 `record: {"output":true}`로 저장하며, 파형에 `<ID>_out` 채널(단위 `1`)을 추가합니다. 시각 0에는 첫 갱신값을 기록합니다. 이후 기록 시각에 제어 출력이 바뀌면 같은 시각의 왼쪽·오른쪽 행을 기록합니다. 스위치 에지와 제어 갱신이 겹치면 두 변화를 같은 두 행에 담습니다. 부동소수점 반올림 오차만큼 떨어진 적분 격자, 스위치 에지, 제어 샘플과 종료 시각은 한 시각으로 처리합니다. 종료점에 합쳐진 행은 지정한 `stopTime_s`에 기록합니다. `outputStep_s`를 지정하면 그 기록 격자 밖의 샘플은 시뮬레이션에는 쓰이지만 파형에서 생략됩니다. 전체 계단 파형을 보려면 `outputStep_s`를 생략합니다.

## 파형 파일

`.litzwave` 파일은 8바이트 서명 `LITZWV02`, 행 수(u64), 채널 메타데이터의 바이트 길이(u32), UTF-8 JSON 채널 배열, 원본 데이터 순서로 저장합니다. 채널 배열의 첫 항목은 `{"name":"time","unit":"s"}`입니다. 이어지는 항목은 `VC_V` 같은 채널 이름과 단위(`V`, `A`, 제어 신호의 `1`)를 담습니다. 원본 데이터는 시간순 고정 폭 행으로 구성되며, 각 행에 채널 배열 순서대로 IEEE 754 binary64 값이 들어갑니다. 모든 바이너리 숫자는 리틀엔디언입니다.
