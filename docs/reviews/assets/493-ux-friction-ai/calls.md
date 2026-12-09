# CLI 호출 일지

같은 빌드로 재현할 때는 빈 작업 폴더에서 시작한다. 각 행의 명령 앞에 실행 파일을 붙인다. `REV`는 바로 앞에서 같은 파일을 읽은 `inspect.revision`이다. [편집 배치](batches.json)의 키가 표의 파일명이다. 회로 사본과 파형은 각자 작업 폴더에 생성한다. B는 개루프 사본, C와 E는 각각 새 `examples/rc.litzsim` 사본, D의 여섯 파일은 각각 최초 개루프 사본이다. H는 정리한 개루프 사본, G2는 정리 전 폐루프 사본이다.

종료는 프로세스 코드, B는 표준 출력과 표준 오류를 UTF-8·LF로 환산한 바이트 수다. 긴 구조 응답은 필요한 값만 발췌했다. 두 번째 `serve` 호출은 오류 응답 뒤 정상 EOF로 종료했다.

| 순서 | 작업 | 명령 (litzsim 뒤 인수) | 종료 | B | 출력 발췌 |
|---:|---|---|---:|---:|---|
| 1 | A | `--help` | 0 | 864 | Usage: litzsim [--help \| --version \| COMMAND] |
| 2 | A | `apply --schema` | 0 | 8947 | schema, examples |
| 3 | A | `serve ← stdin create open.litzsim` | 0 | 494 | create open.litzsim → ok |
| 4 | A | `parts inductor` | 0 | 406 | 단자 p, n |
| 5 | A | `parts diode` | 0 | 525 | 단자 a, k |
| 6 | A | `parts pwm` | 0 | 339 | 단자 out |
| 7 | A | `parts ground` | 0 | 219 | 단자 ref |
| 8 | A | `inspect open.litzsim --json` | 0 | 494 | 0소자, missingPins=[] |
| 9 | A | `apply open.litzsim --expect REV --ops A-00.ops.json` | 0 | 12277 | 27개 연산 적용 |
| 10 | A | `run open.litzsim open.litzwave` | 0 | 267 | 51657행, time, C1_V |
| 11 | A | `measure open.litzwave --channel C1_V --from 0.0118 --to 0.012` | 0 | 409 | C1_V, min 4.99807364, max 5.00171926 |
| 12 | B | `inspect closed.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 13 | B | `apply closed.litzsim --expect REV --ops B-01.ops.json` | 0 | 21362 | 29개 연산 적용 |
| 14 | B | `run closed.litzsim closed.litzwave` | 0 | 269 | 51673행, time, C1_V |
| 15 | B | `measure closed.litzwave --channel C1_V --from 0.006 --to 0.012` | 0 | 385 | C1_V, min 4.3172208, max 5.48093458 |
| 16 | C | `inspect rc.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 17 | C | `run rc.litzsim rc.litzwave` | 0 | 263 | 501행, time, VC_V |
| 18 | C | `measure rc.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 371 | VC_V, min 4.99999999e-09, max 3.16061812 |
| 19 | C | `inspect rc.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 20 | C | `apply rc.litzsim --expect REV --ops C-02.ops.json` | 0 | 6745 | 1개 연산 적용 |
| 21 | C | `run rc.litzsim rc2.litzwave` | 0 | 264 | 501행, time, VC_V |
| 22 | C | `measure rc2.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 362 | VC_V, min 2.5e-09, max 1.96734986 |
| 23 | E | `inspect r500.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 24 | E | `apply r500.litzsim --expect REV --ops E-03.ops.json` | 0 | 6744 | 1개 연산 적용 |
| 25 | E | `run r500.litzsim r500.litzwave` | 0 | 265 | 501행, time, VC_V |
| 26 | E | `measure r500.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 353 | VC_V, min 9.99999998e-09, max 4.3233687 |
| 27 | E | `inspect r750.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 28 | E | `apply r750.litzsim --expect REV --ops E-04.ops.json` | 0 | 6744 | 1개 연산 적용 |
| 29 | E | `run r750.litzsim r750.litzwave` | 0 | 265 | 501행, time, VC_V |
| 30 | E | `measure r750.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 373 | VC_V, min 6.66666666e-09, max 3.68204034 |
| 31 | E | `inspect r1000.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 32 | E | `apply r1000.litzsim --expect REV --ops E-05.ops.json` | 0 | 6737 | 1개 연산 적용 |
| 33 | E | `run r1000.litzsim r1000.litzwave` | 0 | 266 | 501행, time, VC_V |
| 34 | E | `measure r1000.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 371 | VC_V, min 4.99999999e-09, max 3.16061812 |
| 35 | E | `inspect r1500.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 36 | E | `apply r1500.litzsim --expect REV --ops E-06.ops.json` | 0 | 6747 | 1개 연산 적용 |
| 37 | E | `run r1500.litzsim r1500.litzwave` | 0 | 266 | 501행, time, VC_V |
| 38 | E | `measure r1500.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 373 | VC_V, min 3.33333333e-09, max 2.43292074 |
| 39 | E | `inspect r2000.litzsim --json` | 0 | 1652 | 5소자, missingPins=[] |
| 40 | E | `apply r2000.litzsim --expect REV --ops E-07.ops.json` | 0 | 6745 | 1개 연산 적용 |
| 41 | E | `run r2000.litzsim r2000.litzwave` | 0 | 266 | 501행, time, VC_V |
| 42 | E | `measure r2000.litzwave --channel VC_V --from 0 --to 0.001` | 0 | 362 | VC_V, min 2.5e-09, max 1.96734986 |
| 43 | D | `inspect ground.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 44 | D | `apply ground.litzsim --expect REV --ops D-08.ops.json` | 0 | 11326 | 1개 연산 적용 |
| 45 | D | `inspect ground.litzsim --json` | 0 | 2160 | 7소자, missingPins=[] |
| 46 | D | `run ground.litzsim ground.litzwave` | 1 | 104 | invalidCircuit / Missing reference ground |
| 47 | D | `inspect floating.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 48 | D | `apply floating.litzsim --expect REV --ops D-09.ops.json` | 0 | 11748 | 1개 연산 적용 |
| 49 | D | `inspect floating.litzsim --json` | 0 | 2293 | 8소자, missingPins=['R1.p'] |
| 50 | D | `run floating.litzsim floating.litzwave` | 1 | 100 | invalidCircuit / Unconnected pins: R1.p |
| 51 | D | `inspect reversed.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 52 | D | `apply reversed.litzsim --expect REV --ops D-10.ops.json` | 0 | 12552 | 4개 연산 적용 |
| 53 | D | `inspect reversed.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 54 | D | `run reversed.litzsim reversed.litzwave` | 0 | 271 | 54001행, time, C1_V |
| 55 | D | `measure reversed.litzwave --channel C1_V --from 0.0118 --to 0.012` | 0 | 414 | C1_V, min 0.208230098, max 0.211262208 |
| 56 | D | `inspect badkey.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 57 | D | `apply badkey.litzsim --expect REV --ops D-11.ops.json` | 1 | 113 | operationFailed / unknown parameter: foo |
| 58 | D | `inspect units.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 59 | D | `apply units.litzsim --expect REV --ops D-12.ops.json` | 0 | 11962 | 1개 연산 적용 |
| 60 | D | `inspect units.litzsim --json` | 0 | 2299 | 8소자, missingPins=[] |
| 61 | D | `run units.litzsim units.litzwave` | 0 | 268 | 51657행, time, C1_V |
| 62 | D | `measure units.litzwave --channel C1_V --from 0.0118 --to 0.012` | 0 | 409 | C1_V, min 4.99807364, max 5.00171926 |
| 63 | D | `inspect cycle.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 64 | D | `apply cycle.litzsim --expect REV --ops D-13.ops.json` | 0 | 14348 | 4개 연산 적용 |
| 65 | D | `inspect cycle.litzsim --json` | 0 | 2772 | 10소자, missingPins=[] |
| 66 | D | `run cycle.litzsim cycle.litzwave` | 1 | 107 | invalidCircuit / Algebraic loop: GAIN1, GAIN2 |
| 67 | B | `measure closed.litzwave --channel C1_V --from 0.006 --to 0.012` | 0 | 385 | C1_V, min 4.3172208, max 5.48093458 |
| 68 | B | `measure closed.litzwave --channel C1_V --from 0.01199 --to 0.012` | 0 | 420 | C1_V, min 4.99904335, max 5.00267676 |
| 69 | B | `measure closed.litzwave --channel C1_V --from 0.009000000000000001 --to 0.012` | 0 | 413 | C1_V, min 4.9983645, max 5.01131569 |
| 70 | B | `measure closed.litzwave --channel C1_V --from 0.007500000000000001 --to 0.012` | 0 | 401 | C1_V, min 4.96427552, max 5.08779626 |
| 71 | B | `measure closed.litzwave --channel C1_V --from 0.006750000000000001 --to 0.012` | 0 | 416 | C1_V, min 4.80227833, max 5.20187516 |
| 72 | B | `measure closed.litzwave --channel C1_V --from 0.007125000000000001 --to 0.012` | 0 | 431 | C1_V, min 4.90066765, max 5.08779626 |
| 73 | B | `measure closed.litzwave --channel C1_V --from 0.006937500000000001 --to 0.012` | 0 | 417 | C1_V, min 4.90066765, max 5.20187516 |
| 74 | B | `measure closed.litzwave --channel C1_V --from 0.007031250000000001 --to 0.012` | 0 | 429 | C1_V, min 4.90066765, max 5.15594989 |
| 75 | B | `measure closed.litzwave --channel C1_V --from 0.007078125000000001 --to 0.012` | 0 | 429 | C1_V, min 4.90066765, max 5.09018231 |
| 76 | B | `measure closed.litzwave --channel C1_V --from 0.007054687500000001 --to 0.012` | 0 | 427 | C1_V, min 4.90066765, max 5.1259165 |
| 77 | B | `measure closed.litzwave --channel C1_V --from 0.007066406250000001 --to 0.012` | 0 | 411 | C1_V, min 4.90066765, max 5.10921428 |
| 78 | B | `measure closed.litzwave --channel C1_V --from 0.007072265625000001 --to 0.012` | 0 | 430 | C1_V, min 4.90066765, max 5.09636055 |
| 79 | B | `measure closed.litzwave --channel C1_V --from 0.007069335937500001 --to 0.012` | 0 | 421 | C1_V, min 4.90066765, max 5.10338762 |
| 80 | B | `measure closed.litzwave --channel C1_V --from 0.007070800781250001 --to 0.012` | 0 | 420 | C1_V, min 4.90066765, max 5.09926557 |
| 81 | B | `measure closed.litzwave --channel C1_V --from 0.007070068359375001 --to 0.012` | 0 | 416 | C1_V, min 4.90066765, max 5.10127258 |
| 82 | G | `wave closed.litzwave --channel C1_V --from 0.006 --to 0.0061 --pixels 16` | 0 | 2102 | 33점 |
| 83 | F | `layout --help` | 0 | 2248 | Usage: litzsim layout FILE --json |
| 84 | F | `layout open.litzsim --json` | 0 | 10541 | 교차 1, 꺾임 9, 겹침 0 |
| 85 | F | `layout closed.litzsim --json` | 0 | 18612 | 교차 5, 꺾임 13, 겹침 0 |
| 86 | F | `inspect open.litzsim --json` | 0 | 2298 | 8소자, missingPins=[] |
| 87 | F | `apply open.litzsim --expect REV --ops F-14.ops.json` | 0 | 11259 | 6개 연산 적용 |
| 88 | F | `layout open.litzsim --json` | 0 | 9754 | 교차 0, 꺾임 4, 겹침 0 |
| 89 | F | `inspect closed.litzsim --json` | 0 | 4002 | 14소자, missingPins=[] |
| 90 | F | `apply closed.litzsim --expect REV --ops F-15.ops.json` | 0 | 20156 | 7개 연산 적용 |
| 91 | F | `layout closed.litzsim --json` | 0 | 17894 | 교차 2, 꺾임 10, 겹침 2 |
| 92 | F | `parts label` | 0 | 362 | 단자 p |
| 93 | F | `inspect closed.litzsim --json` | 0 | 4081 | 14소자, missingPins=[] |
| 94 | F | `apply closed.litzsim --expect REV --ops F-16.ops.json` | 0 | 21379 | 10개 연산 적용 |
| 95 | F | `layout closed.litzsim --json` | 0 | 18796 | 교차 0, 꺾임 12, 겹침 0 |
| 96 | F | `run closed.litzsim redrawn.litzwave` | 0 | 270 | 51673행, time, C1_V |
| 97 | F | `measure redrawn.litzwave --channel C1_V --from 0.006 --to 0.012` | 0 | 385 | C1_V, min 4.3172208, max 5.48093458 |
| 98 | H | `inspect shared.litzsim --json` | 0 | 2363 | 8소자, missingPins=[] |
| 99 | H | `inspect shared.litzsim --json` | 0 | 2363 | 8소자, missingPins=[] |
| 100 | H | `apply shared.litzsim --expect REV --ops H-17.ops.json` | 0 | 11470 | 1개 연산 적용 |
| 101 | H | `serve ← stdin save shared.litzsim` | 0 | 245 | diskRevisionConflict / Circuit revision conflict |
| 102 | H | `inspect shared.litzsim --json` | 0 | 2385 | 8소자, missingPins=[] |
| 103 | H | `run shared.litzsim shared.litzwave` | 0 | 271 | 51657행, time, Cout_V |
| 104 | H | `measure shared.litzwave --channel C1_V --from 0.0118 --to 0.012` | 1 | 143 | invalidWaveRequest / Unknown waveform channel |
| 105 | H | `measure shared.litzwave --channel Cout_V --from 0.0118 --to 0.012` | 0 | 411 | Cout_V, min 4.99807364, max 5.00171926 |
| 106 | G2 | `inspect long.litzsim --json` | 0 | 4002 | 14소자, missingPins=[] |
| 107 | G2 | `apply long.litzsim --expect REV --ops G2-18.ops.json` | 0 | 20766 | 1개 연산 적용 |
| 108 | G2 | `run long.litzsim long.litzwave` | 0 | 269 | 1548073행, time, C1_V |
| 109 | G2 | `wave long.litzwave --channel C1_V --from 0.006 --to 0.0061 --pixels 16` | 0 | 2102 | 33점 |
| 110 | G2 | `measure long.litzwave --channel C1_V --from 0.006 --to 0.0061` | 0 | 418 | C1_V, min 4.34716185, max 5.00597439 |
