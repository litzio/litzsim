# 실제 Host에서 화면 확인하기

Windows x64에서 Edge, Node.js 24.22.3, pnpm 12.5.1, Git, [Rust GNU 툴체인](../../README.md#linkexe를-찾을-수-없을-때)을 준비한다. 저장소 루트에서 실행한다.

```powershell
node scripts/verify-ui.mjs
```

[실행 스크립트](../../scripts/verify-ui.mjs)는 매번 `cargo xtask plugin`을 실행한다. 처음에는 [고정한 Litzio](https://github.com/litzio/litzio/commit/2d3835b9217a7d641b0601a5b008a4f051e46910)를 내려받아 별도 작업 트리에서 잠금 파일대로 설치하고 Editor와 CLI를 빌드한다. 다음부터는 같은 빌드와 그 안의 Playwright를 쓴다. Host는 전용 루프백 포트와 빈 폴더로, Edge는 새 프로필로 열린다. 실행 종료나 Ctrl+C 때 창과 Host를 닫고 세션 폴더를 지운다.

출력 첫 줄의 증거 폴더에서 `screen.png`, 단계별 시간(`verify.log`), 브라우저 오류(`console.log`), `host.log`, 설치 응답(`install.json`)을 확인한다. 실패하면 종료 코드가 0이 아니며 열린 페이지가 있으면 `failure.png`와 접근성 트리(`failure.txt`)도 남긴다. 로그와 실패 화면에는 로컬 정보가 들어갈 수 있다.

## 기능 지도

[자리 지도](../ui-rules.md#자리-지도) · [직접 조작하는 코드](../../scripts/ui-flows.mjs)

| 사용자 이름 | 들어가는 방법과 찾는 기준 | 관련 파일 |
| --- | --- | --- |
| 예제 회로 | 탐색기에서 **폴더 열기…** → **경로 입력**으로 전용 폴더 열기 → 작업 막대 **LitzSim** → 단추 **개루프 벅 컨버터 사본 만들기** → 대화상자 **만들기** | [시작 화면](../../plugin/start-screen.jsx) · [회로 만들기](../../plugin/editor.jsx) |
| 실행과 파형 보기 | 탭 패널 **buck.litzsim** → 단추 **실행** → 상태 **완료** → **파형 보기** → 탭 패널 **파형 · buck.litzsim** → **그래프 1에 신호 추가** → 체크 상자 **VC_V** → Esc | [실행 상태](../../plugin/run-progress.jsx) · [그래프](../../plugin/waveform.jsx) |
| 빠른 삽입 | 시작 화면에서 미리보기가 뜨면 **새 회로…** → **만들기** → 응용 프로그램 **회로도 편집 영역**의 빈 격자 더블클릭 → 텍스트 상자 **삽입할 소자 검색**에 초점 → Esc | [편집기](../../plugin/editor.jsx) |
| 도선 삭제 | **폐루프(이중루프) 벅 컨버터 사본 만들기** → **만들기** → **전체 보기** → 두 소자와 도선 복수 선택 → 도선 우클릭 → 메뉴 항목 **도선 삭제**. SVG는 `data-part`와 `data-net`으로 찾는다. | [편집기](../../plugin/editor.jsx) |

기본 흐름 `waveform`은 첫 그래프에서 VC_V를 켠 뒤 시간과 값이 변하는 표본을 선으로 그린 호출을 검사한다. 파형의 수치 정확도는 판정하지 않는다. 다른 두 흐름은 명령 끝에 `quickInsert` 또는 `wireMenu`를 붙인다.

흐름을 추가하려면 `scripts/ui-flows.mjs`에 `async function myFlow(page, work, log)`를 작성하고 맨 아래 `flows`에 등록한다. `await start(page, work, "새 회로…")`로 시작하면 빈 회로의 도면을 돌려받는다. 역할과 이름으로 대상을 찾고, 기대한 결과가 아니면 오류를 던진다. `node scripts/verify-ui.mjs myFlow`로 실행해 캡처를 확인한 뒤 위 표에 추가한다.
