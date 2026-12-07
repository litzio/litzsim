# 회로 공통 변수와 전달함수 수식

2026-12-07 · [이슈 #364](https://github.com/litzio/litzsim/issues/364) · 구현 전 설계 제안. 검토 기준은 main `7e509f2`다. 엔지니어가 차단 주파수 하나를 고치면 그 값을 쓰는 모든 제어기의 계수와 미리보기가 같은 revision에서 바뀌어야 한다.

## 저장할 원본

다음은 제안 규격의 발췌다. 변수 값과 숫자 소자 필드는 JSON number 또는 수식 문자열이다. 문자열 전체가 식이므로 참조 기호나 선행 등호가 필요 없다. 숫자 입력은 기존 JSON number로 유지한다.

```json
{
  "variables": {"f_sw":"100k","L_f":"100u","f_c":"1k","w_c":"2*pi*f_c","K_p":2},
  "parts": {
    "PWM1":{"type":"pwm","parameters":{"frequency_Hz":"f_sw","duty":0.5}},
    "L1":{"type":"inductor","parameters":{"inductance_H":"L_f","initialCurrent_A":0}},
    "TF1":{"type":"transferFunction","parameters":{"expression":"(K_p*w_c)/(s+w_c)"}},
    "TF2":{"type":"transferFunction","parameters":{"numerator":["K_p*w_c"],"denominator":[1,"w_c"]}}
  }
}
```

- 최상위 `variables`는 이름이 유일한 맵이다. 생략하면 빈 맵이며 빈 맵은 저장 시 생략한다. 원본 문자열을 보존하고 계산값·사용처·구문 트리는 직렬화하지 않는다. 같은 값으로 평가되는 다른 식도 편집 revision을 바꾼다. 기본 ESR과 같은 값으로 평가되어도 식을 생략하면 안 된다.
- 현재 `Circuit`는 미등록 필드를 거부하고 `Document::read`는 v10만 연다. 제안은 #363·#359 병합 후 main 버전 N을 확인하여 N+1을 할당하는 것이다. 직전 N의 유효한 숫자 문서는 기존 판독기로 읽어 빈 변수로 승격하고 명시적 저장 때 N+1로 쓴다. 열기만으로 파일을 바꾸지 않는다. N 파일에 새 표현을 섞으면 거부한다. N 이전 버전의 지원 범위는 기존 판독 정책을 따른다. 구버전 실행기는 N+1을 열 수 없다. 구현 PR에 규격 승인, 예제·README 갱신과 양 버전 왕복 시험을 묶는다. [문서·버전·직렬화](../../crates/litzsim-core/src/circuit/mod.rs)
- `Part.parameters`는 JSON 값 맵이다. `PartDefinition.defaults`의 숫자 슬롯에서만 문자열을 식으로 읽는다. 선택지·라벨·클록 참조·sum의 특수 필드와 simulation 설정은 각자의 규약을 따른다. [부품 정의](../../crates/litzsim-core/src/circuit/library.rs)
- 전달함수는 내림차순 계수 배열 쌍 또는 `expression` 하나를 저장한다. 혼합·누락은 오류다. 어느 모드든 선택적인 `initialState`는 기존 숫자 배열이다. 평가는 기존 배열 계약으로 내린 뒤 `TransferFunction::read`에 맡긴다. 분모 1~3차, 첫 계수 비영, 분자 길이 ≤ 분모 길이, 정규화 유한성, 초기 상태 길이를 그대로 검사한다. 기존 숫자 목록 편집 입력("1 0" 등)은 기존처럼 숫자 배열로 받고 수식 원소는 JSON 배열에서만 받는다. [계수 판독과 편집 입력](../../crates/litzsim-core/src/circuit/transfer.rs)

## 한 개의 Rust 문법

이름은 대소문자를 구별하는 ASCII `[A-Za-z_][A-Za-z0-9_]*`이며 전체 토큰이 일치해야 한다. `pi`, `sqrt`, `s`는 예약한다. 변수에서 소자 필드를 역참조할 수 없다. 스칼라에는 십진수(소수·과학 표기 포함), 이름, 괄호, 단항 ±, 이항 + − * / ^, 상수 pi와 단항 sqrt만 둔다. 결합 강도는 거듭제곱(오른쪽 결합), 단항 부호, 곱·나눗셈, 덧·뺄셈 순이다. `-2^2 = -4`, `2^-2 = 0.25`다.

숫자 뒤에 붙은 접미사 p/n/u/m/k/M/G는 각각 10의 −12/−9/−6/−3/3/6/9승이다. 숫자의 지수부를 먼저 소비하고 접미사는 하나만 허용한다. 그 뒤 식별자 문자가 이어지면 토큰 전체를 거부한다. `100u`, `10k`, `5m`은 각각 0.0001, 10000, 0.005이며 `m` 단독은 변수 이름이다. `10kHz`, `2pi`, `2 f_c`는 오류다. 곱은 `2*pi`처럼 명시한다. 접미사는 배율이며 필드의 기존 SI 단위가 적용된다.

s-수식은 최상위 나눗셈의 양쪽을 s 다항식으로 읽는다. 이름과 s 없는 부분식은 위 스칼라로 평가한다. 다항식 내부 나눗셈의 제수와 sqrt 인수는 스칼라이며 다항식 거듭제곱은 0 이상 정수, 중간 차수는 3 이하다. 약분이나 근 찾기는 하지 않는다. 분모의 기호상 최고차 항이 평가 후 0이 되면 차수를 조용히 줄이지 않고 위치를 진단한다. 예전 JS 입력기의 숫자·pi·s 지원과 프리셋은 회귀 사례로 삼는다. 외부 변수 공유는 2단계 가져오기·내보내기로 분리한다. 외부 링크 동기화·스윕·조건문·사용자 함수·스크립트 실행은 1단계 범위 밖이다. [현재 다항식 파서와 프리셋](../../plugin/transfer-function.js)

## 평가와 실패 시점

1. 원본의 모든 식을 파싱하여 변수→참조 대상과 역방향 직접 사용처를 만든다. 선언 순서에 의존하지 않는다. 이름순으로 순회하며 의존 대상을 먼저 계산하고 방문 중인 노드를 다시 만나면 닫힌 경로를 보고한다. 미사용 변수도 검사한다. 한 revision에서 각 변수는 한 번만 계산한다.
2. 변수값을 소자 슬롯과 전달함수에 대입한다. 0으로 나누기, 음수의 sqrt, 비실수 거듭제곱, 중간 오버플로 등 모든 비유한 결과는 발생 위치에서 실패한다. 변수 자체의 부호는 제한하지 않는다. 예컨대 음수가 저항에 대입되면 해당 소자의 `resistance_ohm > 0` 계약을 위반한다. 현재 일반 숫자 판독은 유한성을 보고 저항의 양수 검사는 해석기 구성 단계에서 한다. 새 규격은 이 지역 제약을 숫자·식 양쪽에 같은 편집 진단으로 앞당긴다. 미접속 등 실행에 필요한 회로 전체 조건은 기존 실행 검사에 둔다. [숫자 필드 검사](../../crates/litzsim-core/src/circuit/mod.rs) · [소자 생성](../../crates/litzsim-core/src/solver.rs)
3. 입력 중 초안은 화면에 남기고 같은 Rust 평가기로 미리 검사한다. 확정 시 후보 사본에서 배치의 최종 참조와 도메인을 검사한다. 실패하면 원본·revision·Undo 이력을 모두 보존한다. 파일 열기와 저장/실행 진입에서도 검증된 문서만 받는다. 저장 오류는 디스크 교체 전, 실행 입력 오류는 run 생성 전에 반환한다.
4. 기존 오류 봉투의 `code/message/targetId`와 배치의 1부터 시작하는 `operation`을 유지한다. 식 오류에는 `reason`(syntax, undefined, cycle, nonFinite, domain, inUse), 원본 JSON Pointer `path`, 필요시 `chain`을 더한다. 예컨대 f_c 변경으로 TF1이 부적정해지면 operation은 f_c를 바꾼 연산, path는 TF1의 expression이다. 순환이면 `["f_c","w_c","f_c"]`를 준다. 여러 원인이면 실패 경로에 관여한 마지막 연산을 지목한다. 파일 입력 오류에는 연산 번호가 없다. [Error](../../crates/litzsim-core/src/circuit/mod.rs)

## 편집·조회 계약

`{"op":"setVariable","name":"f_c","value":"2k"}`는 생성·교체, `{"op":"removeVariable","name":"f_c"}`는 삭제다. 삭제 후 최종 배치에 참조가 남으면 사용처와 함께 거부한다. 이름 변경은 새 이름 정의·참조 수정·기존 이름 삭제 한 배치로 충분하다. GUI와 AI가 같은 `apply`와 예상 revision을 사용한다. 기존 `setParameter`로 스칼라와 배열 원본을 바꾼다. 전달함수 모드 전환도 같은 배치를 쓴다. expression을 설정하면 배열 쌍을 제거하고, expression 모드에서 배열을 설정하면 expression을 제거하며 배치 끝에 두 배열을 모두 요구한다. 이 전환과 계수 쌍 검사는 중간 상태에서 실행하지 않는다. 기존 명시적 분모 차수 편집의 초기 상태 삭제 notice를 유지하되 변수 편집으로 초기 상태가 무효가 되면 배치를 거부한다. [연산·배치·notice](../../crates/litzsim-core/src/circuit/edit.rs)

현재 Undo는 receipt 전후 revision과 이전 문서가 일치해야 복원한다. 편집기에는 Undo 이력이 있다. Redo는 같은 검사에 두 원본 스냅샷의 방향을 뒤집어 적용한다. 새 편집은 Redo 이력을 비우고 충돌하면 어느 쪽도 복원하지 않는다. 바뀐 변수와 영향을 받은 소자 ID를 receipt에 포함해 원본 필드가 동일한 소자도 새 revision으로 갱신한다. 디스크 충돌은 기존 diskRevision으로 판정한다. [파일·스냅샷 저장](../../crates/litzsim-core/src/circuit/file.rs) · [편집기 이력](../../plugin/editor.jsx)

`inspect`는 현재 소자의 parameters를 노출하고 `layout`은 코어 inspection과 부품 정의에서 기하·편집 정보를 만든다. 양쪽에 동일한 revision의 `variables`와 `resolvedParameters` 투영을 추가한다. 예를 들어 f_c 행은 `{"source":"1k","value":1000,"uses":["/variables/w_c"]}`다. w_c 행에는 TF1의 expression과 TF2의 각 계수 원소 경로가 있다. uses는 직접 사용처의 정렬된 중복 없는 목록이다. 파생 변수 행을 따라가면 간접 사용처를 확인할 수 있다. resolvedParameters는 소자 ID·키별 계산 숫자 또는 숫자 배열을 준다. 원본은 기존 문서에 남긴다. [Inspection](../../crates/litzsim-core/src/circuit/mod.rs) · [Layout](../../crates/litzsim-core/src/layout/mod.rs)

## 해석과 실행 스냅샷

현재 CLI의 serve·파일 명령·_solve 분기는 Document를 전달한다. solver API의 인수 자체는 f64 배열이 아니다. 전력 소자와 제어 생성기가 검증된 문서 안의 숫자를 as_f64로 꺼내고 전달함수는 숫자 계수를 읽는다. 따라서 원본·계산값을 같은 필드에서 번갈아 쓰면 기존 expect가 실패할 수 있다. 공통 코어가 검증된 원본에서 **기존 숫자 Document**를 만들고 모든 solver 호출자가 이 투영만 건네도록 한다. 직접 시뮬레이션, run 시작의 probe·warnings·integration_step, source preview, 자식 solve 경로에도 같은 경계를 적용한다. 평가 횟수는 해석 스텝 수에 의존하지 않는다. [CLI 진입](../../crates/litzsim/src/main.rs) · [명령](../../crates/litzsim/src/commands.rs) · [제어 생성](../../crates/litzsim-core/src/solver/control.rs)

run 시작은 예상 revision 확인 후 `runs/<id>/circuit.litzsim`에 작업 문서를 저장한다. 자식은 그 스냅샷을 다시 연다. 변수·원본 수식을 포함한 문서를 저장하고 status의 revision도 원본 기준으로 둔다. 자식이 같은 실행기에서 스냅샷만으로 재평가하므로 원본 회로를 이후 수정해도 계수와 파형을 재현할 수 있다. 실행기 버전 사이의 비트 재현성까지 보장하지 않는다. [실행 생성과 solve](../../crates/litzsim/src/runs.rs)

## 구현 순서와 사전 수락 기준

| PR | 전달 범위 | 병합 전에 확인할 결과 |
| --- | --- | --- |
| 1 · 파일과 평가 | 병렬 규격 PR 병합 후 버전 확정, 원본·숫자 투영, DAG·전달함수 검증, 실행 경계 | 기존 N 예제와 N+1 숫자 문서를 열고 저장·재열기한다. 식 문자열과 참조가 보존되고 미지원 버전은 거부된다. 위 회로의 f_c를 1k→2k로 바꾸면 w_c는 2π×2000, 두 TF의 분자는 2×w_c, 분모는 [1,w_c]로 일치한다(각 값 상대오차 ≤ 1e−14). 고정 숫자 회로와 동일 실행기·제어·초기조건에서 숫자 입력과 파형 행이 일치하고 원본 수정 후 이전 run을 재실행해 같은 행을 얻는다. |
| 2 · 편집과 조회 | 공통 apply·undo와 역방향 복원, inspect/layout, 동일 평가기를 호출하는 읽기 전용 후보 미리보기 | 역순 선언·다단 참조·중복 이름·미정의·순환·SI 경계·0 나눗셈·음수 저항·부적정 전달함수·사용 중 삭제를 검사한다. 실패한 배치는 파일과 이력을 보존한다. 다중 연산과 모드 전환이 한 번에 복원되고 오래된 revision은 거부된다. 양 조회의 계산값·사용처·revision이 일치한다. |
| 3 · 편집기 | 변수 관리 탭에 이름·수식/값·계산 결과(SI)·사용처를 표시하고 대상 소자로 이동한다. 숫자 필드에서 원본을 편집한다. | 같은 수정의 CLI·GUI 결과를 대조한다. 두 전달함수 모드에서 원본 기호식과 평가된 숫자식을 KaTeX로 함께 표시한다. 편집 중 오류 위치를 보여 주고 오래된 응답은 버린다. Windows 화면에서 변경→Undo→Redo→저장→재열기까지 확인한다. |

현재 패널은 JS에서 만든 숫자 계수로 KaTeX를 렌더링한다. 구현 후 Rust가 후보 원본의 파싱·다항식 전개·검증과 표시용 구문 구조를 반환하고, 패널은 허용된 노드와 이스케이프한 이름을 조판한다. 표시용 반올림 결과를 저장하거나 JS에서 다시 평가하지 않는다. 프리셋·계수 입력과 기존 숫자 회로의 표시도 함께 대조한다. [전달함수 패널](../../plugin/transfer-function-panel.jsx) · [현행 전달함수 검증](../reviews/transfer-function-validation.md)
