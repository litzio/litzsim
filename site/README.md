# LitzSim 랜딩 페이지

이 폴더가 그대로 <https://litzio.github.io/litzsim/>에 게시됩니다. 빌드 단계가 없습니다. HTML·CSS·JS를 쓴 그대로 올립니다.

## 구성

| 경로 | 내용 |
| --- | --- |
| `index.html`, `en/index.html` | 한국어 페이지와 영어 페이지. 구조와 링크가 같아야 합니다. |
| `css/site.css` | 스타일. 어두운·밝은 테마의 색은 맨 위 토큰에 있습니다. |
| `js/` | 테마 전환, 등장 효과, 파형 그리기. 스크립트가 꺼져도 본문은 읽힙니다. |
| `data/` | 파형 데이터. `tools/site/build-data.mjs`가 동봉 예제를 실행해 만듭니다. |
| `assets/` | 회로도 SVG(코어의 `layout` 출력), 실제 화면 캡처, 공유 이미지, 아이콘 |
| `fonts/` | 페이지에 쓰인 글자만 담은 글꼴과 고지(`NOTICE.txt`) |

도구는 `tools/site/`에 있습니다.

## 미리 보기

```powershell
node tools/site/serve.mjs
```

게시 주소와 같은 하위 경로 <http://127.0.0.1:4173/litzsim/>에서 엽니다. 페이지 안의 주소는 모두 상대 경로여야 합니다.

## 고칠 때

1. 문구는 `index.html`과 `en/index.html`을 함께 고칩니다. 영어는 한국어의 뜻을 그대로 옮기고 수식어를 더하지 않습니다.
2. 글자가 바뀌었으면 [글꼴](#글꼴)을 다시 만듭니다.
3. `node tools/site/check.mjs`를 통과시킵니다. 저장소 밖 링크까지 확인하려면 `--online`을 붙입니다.
4. 미리 보기에서 넓은 화면과 휴대폰 폭, 밝은·어두운 테마를 눈으로 확인합니다.

매주 수요일 한국 시각 오전 10시 17분에 외부 링크를 검사하도록 예약했습니다. PR 검사에서는 외부 사이트에 접속하지 않습니다.
직접 실행하려면 GitHub의 **Actions → Landing page links → Run workflow**에서 `main`을 선택합니다.
실패한 주소와 사유는 실행 기록의 **Check landing page and external links** 단계에서 확인합니다.

## 사실만 쓴다

- 제목과 첫 문장은 독자가 할 수 있는 일이나 파형에서 관찰할 현상부터 씁니다. 그림 설명은 회로, 신호, 관찰 시점을 짚습니다. 캡처나 파형을 만든 과정은 재현 절차 링크로 안내합니다.
- 주장과 수치는 저장소 문서나 실행 결과로 확인합니다. 비교표에는 회로·운전 조건·구간·허용 차이를 적고, 바로 곁에 근거 링크와 기준을 벗어난 결과를 둡니다. 근거는 아래 [수치의 근거](#수치의-근거)에 한 줄씩 남깁니다.
- 개발 단계와 배포 형태는 개발 현황과 설치 안내에 적습니다. 목표로 삼은 시스템과 현재 실행할 수 있는 예제를 구분합니다.
- 없는 사용자·후기·로고·평점·기능을 쓰지 않습니다. 초기 단계이고 외부 사용자가 없다는 사실을 가리지 않습니다.
- 다른 시뮬레이터의 이름을 적지 않습니다. 대조 기준은 "기준 도구"라고 부르고, 어떤 도구인지는 링크한 대조 기록에 있습니다(소유자 지시, 2026-12-09). `check.mjs`가 이 규칙을 검사합니다.
- 제품 화면은 실제 Litzio에서 찍은 캡처만 씁니다. 파형과 회로도는 동봉 예제를 `litzsim`으로 실행·배치한 출력만 씁니다. 손으로 그린 가짜 파형을 넣지 않습니다.
- 설치 방법은 저장소 [README](../README.md#외부-pc에서-설치하기)와 같아야 합니다. 다르면 README에 맞춥니다.
- 추적·분석 스크립트, 쿠키, 광고, 다른 서버에서 불러오는 파일을 넣지 않습니다. 브라우저에 남기는 것은 테마 선택(`localStorage`의 `litzsim-theme`) 하나이고 어디로도 보내지 않습니다.
- 캡처·본문·소스에 로컬 경로, 계정 이름, PC 이름, 이메일이 나오지 않게 합니다.

## 그림과 데이터를 다시 만들기

### 파형과 회로도

```powershell
cargo build --release -p litzsim
node tools/site/build-data.mjs
```

`examples/catalog.json`의 예제 중 `tools/site/example-channels.json`에 있는 회로만 `litzsim run`으로 실행하고, 제품의 파형 화면이 쓰는 `litzsim wave`(구간별 최소·최대)로 줄여 `data/*.json`에 씁니다. 회로도는 `litzsim layout --json`의 결과를 플러그인과 같은 배선 규칙(`plugin/rules.js`)으로 그려 `assets/schematic-*.svg`에 씁니다. 스크립트가 꺼진 브라우저용 정지 그림 `assets/wave-*.svg`도 같은 실행에서 나옵니다. 카드에 그릴 신호는 `tools/site/example-channels.json`에서 고릅니다. 소개할 예제는 카탈로그에 있는지 확인한 뒤 채널표와 두 페이지의 예제 목록에 함께 추가합니다.

페이지 본문에 적은 행 수(280,001행, 124,801행 등)는 이 실행의 결과입니다. 해석기가 바뀌어 값이 달라지면 본문도 고칩니다.

### 화면 캡처

1. SDK 0.63.0 이상을 포함한 Litzio를 실행하고 `cargo xtask plugin`으로 만든 LitzSim을 등록합니다.
2. 브라우저 화면을 1440×900, 배율 2로 두고(결과 2880×1800) 밝은 테마와 어두운 테마에서 각각 찍습니다. 동봉 `examples/`의 사본만 엽니다. 탐색기는 접어 둡니다(폴더 경로가 보이지 않게).
   - `shot-editor-{dark,light}.png`: `buck-dual-loop.litzsim`을 열고 **전체 보기**.
   - `shot-popover-{dark,light}.png`: 같은 회로에서 속성 패널을 숨기고 `PI_I`를 더블클릭.
   - `shot-wave-{dark,light}.png`: `pfc.litzsim`을 실행하고 파형 화면에 그래프 세 개(`L1_A`·`L2_A`, `Cdc_V`, `Duty1_out`)를 만들고 커서를 켠 뒤 회로 탭을 닫음.
3. 찍은 그림을 열어 로컬 경로나 계정 이름이 보이지 않는지 확인합니다.
4. 여섯 장을 한 폴더에 두고 변환합니다. Pillow가 필요합니다.

```powershell
python tools/site/images.py <캡처 폴더>
```

AVIF·WebP 두 크기, 공유 이미지 `og.jpg`·`og-en.jpg`, 아이콘 PNG가 `assets/`에 생깁니다. 원본 PNG는 커밋하지 않습니다.

### 글꼴

```powershell
python tools/site/fonts.py --sans PretendardVariable.woff2 --mono jetbrains-mono-latin-wght-normal.woff2
```

두 페이지와 스크립트·데이터에 나오는 글자만 남긴 글꼴과 `fonts/fonts.css`를 만듭니다. fonttools와 brotli가 필요합니다. 원본 글꼴은 저장소에 두지 않습니다. `npm pack pretendard@1.3.9`의 `dist/web/variable/woff2/`와 `npm pack @fontsource-variable/jetbrains-mono`의 `files/`에서 얻습니다.

## 외부 자산과 라이선스

| 자산 | 출처 | 라이선스 |
| --- | --- | --- |
| `fonts/litzsim-site-sans-page.woff2` | [Pretendard](https://github.com/orioncactus/pretendard) Variable 1.3.9의 부분집합 | SIL OFL 1.1. 예약 이름 때문에 "LitzSim Site Sans"로 바꿈 |
| `fonts/litzsim-site-mono-page.woff2` | [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) 2.211(가변, 라틴)의 부분집합 | SIL OFL 1.1. "LitzSim Site Mono"로 바꿈 |
| `assets/shot-*`, `og*.jpg` 속 화면 | [Litzio](https://github.com/litzio/litzio)에서 실행한 LitzSim의 캡처 | Litzio와 LitzSim 모두 MIT |

저작권 고지와 라이선스 전문은 [`fonts/NOTICE.txt`](fonts/NOTICE.txt)에 있습니다. 그 밖의 외부 코드·그림·아이콘은 없습니다. 마크와 장식은 이 저장소에서 그렸습니다.

## 게시

`.github/workflows/pages.yml`이 main에 `site/**`가 바뀌어 올라오면 이 폴더를 GitHub Pages에 올립니다. 손으로 실행할 수도 있습니다. 저장소 설정에서 Pages의 원본이 **GitHub Actions**여야 합니다.

## 수치의 근거

| 페이지의 주장 | 근거 |
| --- | --- |
| PFC 140 ms를 500 ns 간격으로 해석하고 1 µs 간격으로 기록한 280,001행, 62.5 kHz·180° 캐리어, 50 Hz, 40 ms에 부하 50% → 100% | `examples/pfc.litzsim`, `tools/site/build-data.mjs` 실행 결과 |
| 이중루프 벅 12 ms · 124,801행, 6 ms 부하 계단 | `examples/buck-dual-loop.litzsim`, 같은 실행 결과 |
| 페이지의 예제 24개가 끝까지 실행됨 | `tools/site/example-channels.json`에 있는 회로별 `litzsim run` 결과(경고 0건) |
| 전류계 삽입·실행·측정 기록 | `examples/buck.litzsim` 사본에 CLI를 직접 실행한 출력 |
| 허용 차이 — 평균·RMS·피크 1%, 리플 5% | [제품 목적](../docs/purpose.md#정확도와-속도) |
| CLLC 세 조건의 차이와 실행시간, 충전 전류 증가량 차이 1.36%와 게이트 전환 시 401 V 초과 표본 | [개루프·전류 폐루프 대조](../docs/spikes/2026-12-08-psim-cllc-reference.md), [주파수 스텝 대조](../docs/spikes/2026-12-08-psim-cllc-edf.md) |
| 개루프 3 ms가 1.17초가 됨 | [PR #466](https://github.com/litzio/litzsim/pull/466)의 계측 표 |
| 500 kHz 벅의 200 ns·100 ns | [CLI 안내](../docs/guide/cli.md#cli로-회로-해석하기), [해석 간격 기록](../docs/spikes/2026-12-08-buck25-psim-step.md) |
| 스위치 모델, 적분법, 전환 시각 | [CLI 안내](../docs/guide/cli.md#cli로-회로-해석하기) |
| 편집·값 팝오버·파형·측정·실행 관리 기능 | [사용 안내](../docs/README.md#사용-안내)의 각 문서 |
| 네 가지 경계, 목표와 첫 시스템 | [제품 목적](../docs/purpose.md) |
| 설치 순서, SDK 0.63.0, Rust 1.89 | [README](../README.md#외부-pc에서-설치하기) |
| Releases의 Windows x64 ZIP, 공식 배포처에서 설치 | [배포 절차](../docs/rebuild.md#windows-x64-플러그인-배포), [공식 배포처의 외부 묶음 목록](https://github.com/litzio/plugins/blob/main/catalog-external.txt) |
| 대조 점의 가로 위치 | 표의 값 `p`(%)에서 `(log10(p) + 4) × 20`% |
