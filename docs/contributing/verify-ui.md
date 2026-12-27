# 실제 Host에서 화면 확인하기

Windows x64에서 Edge, [`.node-version`](../../.node-version)에 지정된 버전의 Node.js, pnpm 12.5.1, Git, [Rust GNU 툴체인](../../README.md#linkexe를-찾을-수-없을-때)을 준비한다. 저장소 루트에서 실행한다.

```powershell
node scripts/verify-ui.mjs
```

[실행 스크립트](../../scripts/verify-ui.mjs)는 실행할 흐름이 있으면 한 번 `cargo xtask plugin`을 실행한다. 처음에는 [고정한 Litzio](https://github.com/litzio/litzio/commit/646512ec919944ac3134dffbed77193c8edd03d3)를 내려받아 별도 작업 트리에서 잠금 파일대로 설치하고 Editor와 CLI를 빌드한다. 다음부터는 같은 빌드와 그 안의 Playwright를 쓴다. 한 명령에서 Host와 Edge는 한 번만 시작한다. 각 흐름에는 전용 작업 폴더와 새 브라우저 컨텍스트를 주고, 전용 Host의 LitzSim 저장소도 매번 비운다. 실행 종료나 Ctrl+C 때 창과 Host를 닫고 세션 폴더를 지운다.

출력의 `Evidence` 폴더에 단계별 시간(`verify.log`), `host.log`, 설치 응답(`install.json`)이 남는다. 각 흐름의 하위 폴더에는 캡처(`screen.png`)와 브라우저 오류(`console.log`)가 남는다. 실패한 페이지는 `failure.png`와 접근성 트리(`failure.txt`)를 남긴다. 남은 흐름은 계속 실행하며 하나라도 실패하면 종료 코드는 0이 아니다. 로그와 실패 화면에는 로컬 정보가 들어갈 수 있다.

## 기능 지도

```powershell
node scripts/verify-ui.mjs --list
node scripts/verify-ui.mjs editHistory variables
node scripts/verify-ui.mjs --all
node scripts/verify-ui.mjs --changed
```

- `--list`는 [흐름 파일](../../scripts/ui-flows/)에서 이름, 확인할 결과, 관련 파일을 읽어 출력한다. 빌드나 Host 실행은 하지 않는다. 화면에서 각 기능의 위치는 [자리 지도](../ui-rules.md#자리-지도)를 본다.
- 이름을 나열하면 지정한 순서로, `--all`은 모든 흐름을 파일 이름순으로 실행한다. 인자가 없으면 `waveform`으로 개루프 벅을 실행해 첫 그래프의 VC_V 선과 확대·이동 후 새 구간이 그려지는지 확인한다. 파형의 수치 정확도는 판정하지 않는다.
- `--changed`는 로컬 `origin/main`과 현재 작업 트리에서 달라진 `plugin/` 파일을 기준으로 고른다. 추적하지 않는 새 파일도 포함하고 무시된 파일과 `*.test.mjs`는 제외한다. 어떤 흐름도 덮지 않는 파일은 이름을 표시한다. 해당 흐름이 없으면 빌드 없이 끝난다.

### 흐름 추가

[scripts/ui-flows/quickInsert.mjs](../../scripts/ui-flows/quickInsert.mjs)처럼 `scripts/ui-flows/<이름>.mjs` 파일 하나를 만든다. 파일 이름이 실행 이름이다. 사용자 기능 `feature`, 성공 조건 `expected`, 관련 파일 경로 배열 `files`, 비동기 함수 `run(page, work, log, expect)`를 내보낸다.

[공통 조작](../../scripts/ui-actions.mjs)의 `await start(page, work, "새 회로…")`는 빈 회로의 도면을 돌려준다. 역할과 이름으로 대상을 찾고 화면이 바뀔 때까지 기다린다. 비동기 시험은 관찰할 수 있는 준비·완료 조건에 대기 기한을 두고 실패하면 마지막 상태를 남긴다. 결과는 Playwright의 `expect`로 확인하거나 오류를 던진다. `node --test "scripts/*.test.mjs"`로 선언과 파일 경로를 검사하고 `node scripts/verify-ui.mjs <이름>`으로 실행해 캡처를 확인한다.
