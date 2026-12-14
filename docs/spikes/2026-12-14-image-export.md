# 회로도·파형 그림 내보내기와 파형 그림 복사 — 종합 결정

- Status: Accepted (소유자 승인 2026-12-14)
- 근거: 아스트라(Codex gpt-6.3-astra)·네온(Gemini 4 Neon) 독립 설계 두 건을 오케스트레이터가 종합. 원문은 이 문서 아래 "두 설계의 요지"에 요약.

## 결정
1. CLI는 SVG 파일을 만든다. `litzsim schematic FILE OUT.svg [--in NAME]`(회로도), `litzsim plot WAVE|RUN_DIR OUT.svg --panel a,b [--panel c ...] [--from T0] [--to T1]`(파형). `--channels a,b`는 `--panel` 하나의 별칭. 출력은 `.svg`만 받고, 같은 이름 파일은 원자적으로 덮어쓴다(보고서 그림을 다시 뽑는 흐름).
2. SVG 작성기는 CLI 크레이트에 둔다(코어에 SVG·글꼴 의존 없음). 도면의 표시 의미(소자 상태, 통과 선, 블록 신호 화살표 위치 등 지금 화면에만 있는 기하)는 코어 layout 결과로 옮겨 화면과 SVG가 같은 데이터를 읽는다.
3. 회로도 SVG: 화면과 같은 선·기호·라벨·점프·분기점·상태 표시, 밝은 바탕(흰색), 격자·선택·기록 배지·편집 손잡이·진단 상자 제외(진단은 `--issues`로 켤 수 있음), 사방 여백, viewBox 1단위=1px.
4. 파형 SVG: 패널을 위에서 아래로 쌓고 시간축을 맞춘다. 색·눈금(1-2-5, 간격 기준)·SI 표기·범례 규칙은 파형 화면(plugin/plot.js, waveform.jsx)과 같게 하고, Rust와 JS가 같은 시험 값(niceStep·ticks·tickLabels·formatSI·색 순서)을 검사해 어긋남을 막는다. 자동 Y 범위는 **고른 구간의 극값** 기준(화면과 의도적 차이). 축약은 기존 `Waveform::view`의 픽셀별 min/max를 쓴다.
5. 파형 화면 그림 복사: 그래프 하나 복사 아이콘은 각 그래프 머리 오른쪽 아이콘 줄(삭제와 떨어진 자리), 전체 복사 아이콘은 파형 화면 위 "전체 보기" 옆. Lucide `Copy`→복사 직후 `Check`. 클립보드는 `image/png` 하나, 어두운 테마여도 흰 바탕, 2배 해상도, 파일명·범례·축·눈금·켜진 A/B 커서 포함, 단추·포인터·측정표 제외. 그리기는 **화면의 기존 Canvas 그리기를 화면·복사 공용으로 나눠 재사용**한다(CLI SVG를 화면에서 래스터화하지 않음).
6. 아이콘 자리는 구현 전에 실제 Litzio 창 시안(넓은·좁은 폭, 밝은·어두운 테마)으로 소유자 확인.
7. CLI PNG(resvg 등)와 큰 파일 부분 읽기는 필요가 확인되면 나중에.

## 순서
1. 회로도 SVG([#701](https://github.com/litzio/litzsim/issues/701)) → 2. 파형 SVG([#703](https://github.com/litzio/litzsim/issues/703)) → 3. 복사 아이콘 시안([#702](https://github.com/litzio/litzsim/issues/702))(소유자 승인 게이트) → 4. 그래프 하나 복사 → 전체 복사 → 5. 필요 시 CLI PNG·부분 읽기.

## 확인할 위험
- 한 픽셀 안의 계단 전환(같은 시각 두 행)이 축약 뒤에도 수직으로 남는지: 아스트라는 현재 `emit`이 짝을 다 내지 않을 수 있다고 지적(crates/litzsim-core/src/waves.rs의 emit), 네온은 보존된다고 봄 → 2단계에서 PWM 에지 시험으로 판정.
- 실제 Litzio 데스크톱에서 `navigator.clipboard.write`(ClipboardItem image/png, Promise<Blob>)가 되는지 미확인 → 4단계 첫머리에서 확인.
- 50신호×500만 행 파일의 plot 메모리·시간 미확인(현재 전체 적재) → 2단계에서 실측.
- SVG 글꼴: Pretendard → Noto Sans KR → Malgun Gothic 대체 목록, 다른 PC 글리프 일치는 보장하지 않음.

## 두 설계의 요지
- 아스트라: SVG 작성기는 CLI `render` 모듈, 화면 복사도 같은 Rust SVG를 화면에서 PNG로(그리기 한 벌), Y는 기록 전체 기준, `--channel … --next`, 기존 파일 보존, 축약 emit의 계단 짝 누락 지적, 스트리밍 조회 제안.
- 네온: SVG 렌더러는 코어 export 모듈, 화면 복사는 기존 Canvas 재사용(웹폰트·화면 상태 그대로, IPC 없음)+공통 시험 벡터, Y는 구간 기준, `--panel` 반복, 덮어쓰기, 진단 상자 기본 숨김.
- 종합: 화면 복사는 네온(화면 상태·글꼴 충실, 작음), 작성기 위치는 아스트라(코어는 표시 의미만), 계단 짝은 시험으로 판정.
