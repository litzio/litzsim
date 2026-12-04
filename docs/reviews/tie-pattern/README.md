# #257 계측 재현

Windows x64의 GNU Rust release CLI에서 실행한다. PLECS는 사용하지 않는다.
`LITZSIM_COMPARE_TRAPEZOID`는 이 진단 브랜치와 기준 사다리꼴 CLI에서
적분법만 선택한다. `LITZSIM_257_ROWS`는 브리지의 정확 탐색과 출발을,
`LITZSIM_257_PHASES`는 중첩을 뺀 단계별 벽시계를 표준 오류에 기록한다.
별도 실행에서 `LITZSIM_257_CYCLES`를 함께 켜면 #255의 스레드 사이클을 단계별로 읽는다. 정확 해의 유리수 값은 파형과 별도로 저장한다.

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
cargo build --release --target-dir target/diag257-current/diagnostic-build
New-Item -ItemType Directory -Force target/diag257-current/main-pure, target/diag257-current/main-source
Copy-Item target/diag257-current/diagnostic-build/release/litzsim.exe target/diag257-current/diag.exe
git archive --format=tar -o target/diag257-current/main-source.tar c87203a
tar -xf target/diag257-current/main-source.tar -C target/diag257-current/main-pure
tar -xf target/diag257-current/main-source.tar -C target/diag257-current/main-source
cargo build --release -p litzsim --manifest-path target/diag257-current/main-pure/Cargo.toml --target-dir target/diag257-current/baseline-build
Copy-Item target/diag257-current/baseline-build/release/litzsim.exe target/diag257-current/main-be.exe
python -B docs/reviews/plecs/prepare_cli.py target/diag257-current/main-source --method-only
cargo build --release -p litzsim --manifest-path target/diag257-current/main-source/Cargo.toml --target-dir target/diag257-current/trap-build
Copy-Item target/diag257-current/trap-build/release/litzsim.exe target/diag257-current/main-trap.exe

python -B docs/reviews/tie-pattern/measure.py dump
python -B docs/reviews/tie-pattern/measure.py repeat-dump
python -B docs/reviews/tie-pattern/measure.py phases
python -B docs/reviews/tie-pattern/measure.py cycles
python -B docs/reviews/tie-pattern/measure.py verify
python -B docs/reviews/tie-pattern/analyze.py target/diag257-current/dump.jsonl
```

`walk`는 사전 시드 인증을 제외한 모드 순회 횟수다. `exact_solves`는
시드 인증을 포함한 `candidate_at` 호출 수다. 같은 시드가 순회에서 다시
나오면 기존 `Search`의 재사용 카운터로 센다. `zero_ties`는 최종 해의
0차 전류와 전압이 모두 0인 포트이고, `switches`는 열거한 가지다.
후보 집합에는 꺼진 MOSFET의 몸체 다이오드가 들어갈 수 있다.

`decisive_order`는 계산한 각 가지의 첫 비영 여유 차수 중 최댓값이다.
`generated_order`는 실제 생성한 계수의 최종 차수다. 단계별 시간에서
고정 모드의 격자 시험과 구간 잔여부 전파는 전파에, 비교기 시험과
자연 전환 국소화는 각각 비교기와 근 탐색에 둔다. 제어 갱신·스케줄링 등
계측 범위 밖의 커널 시간은 기타에, CLI 입출력과 시작·종료는 감사·출력에 포함한다.
공유 PC의 동시 부하는 시스템 비유휴 CPU에서 측정 프로세스 CPU를 뺀 값이다.
