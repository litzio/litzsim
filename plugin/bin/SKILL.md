---
name: "회로 편집·해석"
description: "저장된 .litzsim 회로를 편집하고 시뮬레이션을 실행해 파형을 측정합니다."
---

이 SKILL.md가 설치된 디렉터리의 `litzsim.exe`를 절대 경로로 호출한다. PowerShell에서는 SKILL.md의 부모 경로와 `litzsim.exe`를 `Join-Path`로 합치고 `& $cli`로 실행한다. 이 파일은 Host가 스킬과 함께 설치한다.

저장된 `.litzsim` 파일을 CLI로 읽어 소자·단자·revision을 확인하고, 필요한 편집을 CLI 연산으로 적용한 뒤 실행하고 파형을 측정한다. 열린 편집기의 미저장 변경은 다룰 수 없다. 회로 파일을 직접 수정하지 말고 CLI 편집 연산을 사용한다.

명령 구문은 동봉한 CLI의 `--help`가 출력하는 `Usage`를 확인한다. 편집 입력 형식이나 측정값의 의미가 더 필요하면 [LitzSim README의 CLI 절](https://github.com/litzio/litzsim#cli로-회로-편집하기)을 참조한다.
