# 실행 뒤 파형이 옆에 열릴 때 편집 탭 배치

**[#960](https://github.com/litzio/litzsim/issues/960) · 추천: 나안.** 편집 탭이 좁아지면 오른쪽 속성을 왼쪽 보기 아래로 쌓는다. 플러그인만 고치면 되고, 도면을 가리지 않으며, 클릭이 늘지 않는다. 저장된 폭과 열린 패널은 바꾸지 않는다. 파형 탭을 닫거나 경계를 넓혀 편집기 틀이 1100 px 이상이 되면 원래 배치로 돌아온다. 구현은 승인 전이다.

**소유자에게 묻는 것:** 변수 보기를 연 채 실행해 편집 탭이 반으로 줄면, 속성을 변수 표 아래로 옮기는 나안으로 구현할까요?

![나안. 변수 표 아래에 L1 속성이 쌓이고 도면과 파형이 함께 보인다](../reviews/assets/960-run-layout/b-4.png)

## 지금

0.13.2 이후 main(`b133329`)을 1920×1080에서 실행하면 편집 탭은 924 px가 된다. 변수 보기를 열면 도면 최소 폭(240 px)을 지키느라 편집기 틀이 118 px 가로로 넘친다. 속성 칸은 123 px만 보이고 네 칸이 모두 잘린다. [실행 전](../reviews/assets/960-run-layout/now-1.png) → [실행 직후](../reviews/assets/960-run-layout/now-2.png) → [변수 수정](../reviews/assets/960-run-layout/now-3.png) → [속성 수정](../reviews/assets/960-run-layout/now-4.png)(틀을 옆으로 밀어야 보임) → [파형 탭 닫음](../reviews/assets/960-run-layout/now-5.png)

| 왼쪽 보기 (1920, 실행 뒤) | 도면 | 속성 칸 |
| --- | --- | --- |
| 없음 | [562](../reviews/assets/960-run-layout/now-split-none.png) | 215 |
| 부품 | [322](../reviews/assets/960-run-layout/now-split-library.png) | 215 |
| 변수 | [240, 틀 넘침 118](../reviews/assets/960-run-layout/now-2.png) | 123 보임, 모두 잘림 |

실행 전에는 [부품](../reviews/assets/960-run-layout/now-0-library.png) 1246, [없음](../reviews/assets/960-run-layout/now-0-none.png) 1486, 변수 1006 px의 도면이 남는다.

## 세 안

| 안 | 좁아질 때 | 장면 |
| --- | --- | --- |
| 가. 속성은 팝오버 | 오른쪽 속성을 숨긴다. 값은 소자를 더블클릭한 팝오버에서 고치고, 전체 속성과 회로 설정은 도면 위 **L1 속성**·**회로 설정** 단추로 겹쳐 연다. | [1](../reviews/assets/960-run-layout/a-1.png) · [2](../reviews/assets/960-run-layout/a-2.png) · [3](../reviews/assets/960-run-layout/a-3.png) · [4](../reviews/assets/960-run-layout/a-4.png) · [5](../reviews/assets/960-run-layout/a-5.png) |
| **나. 한 열로 쌓기** | 왼쪽 보기를 위, 속성을 아래에 같은 폭으로 둔다. 왼쪽 보기가 없으면 속성은 오른쪽 그대로다. | [1](../reviews/assets/960-run-layout/b-1.png) · [2](../reviews/assets/960-run-layout/b-2.png) · [3](../reviews/assets/960-run-layout/b-3.png) · [4](../reviews/assets/960-run-layout/b-4.png) · [5](../reviews/assets/960-run-layout/b-5.png) |
| 다. 파형을 좁게 | 플러그인은 그대로 두고 Host 그룹 경계를 편집 쪽으로 끈다. 지금도 손으로 끌 수 있고 Host가 비율을 기억한다. 자동으로 하려면 Host가 분할 비율을 받아야 하므로 추천에서 뺐다. | [1](../reviews/assets/960-run-layout/c-1.png) · [2](../reviews/assets/960-run-layout/c-2.png) · [3](../reviews/assets/960-run-layout/c-3.png) · [4](../reviews/assets/960-run-layout/c-4.png) · [5](../reviews/assets/960-run-layout/c-5.png) |

장면은 1 실행 전, 2 실행 직후, 3 `Imax` 수정 중, 4 L1을 골라 인덕턴스 수정 중, 5 파형 탭을 닫은 뒤다. 세 안 모두 5에서 실행 전 폭으로 돌아온다. 다안은 닫은 뒤에도 Host가 끈 비율을 기억해 다음 분할에 쓴다.

## 폭 (변수 보기를 연 채 실행 뒤, CSS px)

| 안 | 창 | 편집 탭 | 도면 | 고치는 칸 | 파형 |
| --- | --- | --- | --- | --- | --- |
| 지금 | 1920×1080 | 924 | 240, 틀 넘침 118 | 속성 123 보임 | 924 |
| 가 | 1920×1080 | 924 | 322 | 팝오버 128 | 924 |
| 나 | 1920×1080 | 924 | 322 | 속성 440 | 924 |
| 다 | 1920×1080 | 1289 | 447 | 속성 215 | 558 |
| 지금 | [1366×768](../reviews/assets/960-run-layout/now-1366.png) | 647 | 86 보임, 틀 넘침 395 | 화면 밖 | 647 |
| 가 | [1366×768](../reviews/assets/960-run-layout/a-1366.png) | 647 | 86 보임, 틀 넘침 155 | 팝오버 128 | 647 |
| 나 | [1366×768](../reviews/assets/960-run-layout/b-1366.png) | 647 | 46 보임, 틀 넘침 195 | 속성 440 | 647 |
| 다 | [1366×768](../reviews/assets/960-run-layout/c-1366.png) | 857 (Host 최대) | 240, 틀 넘침 185 | 속성 56 보임 | 436 |

1366에서는 세 안 모두 변수 보기(최소 440 px)를 연 채로는 도면이 남지 않는다. 왼쪽 보기를 닫으면 가 525, 나·지금 285, 다 495 px가 남는다.

## 잃는 것

- **가**: 기록·배치·단자 연결·상태는 단추를 한 번 더 눌러야 하고, 열면 도면 오른쪽 264 px를 가린다. 회로 설정(종료 시각 등)도 단추 뒤로 간다. 값이 많은 소자는 팝오버가 길어진다.
- **나**: 변수 표가 위쪽 절반(약 390 px)만 쓴다. 이 회로의 두 행은 들어가지만 행이 많으면 스크롤한다. 속성 폭이 왼쪽 패널 폭을 따라 넓어져 부품 보기에서도 속성이 위아래로 짧아진다.
- **다**: 파형이 558 px로 줄어 시간축 눈금이 성기다. 1366에서는 파형 436 px에 편집 탭도 모자란다. 자동 적용은 Host 변경이 필요하다.

## 조건과 미확인

`node scripts/verify-ui.mjs runLayout`의 고정 Litzio(`2d3835b`)·Edge·100%, 창 내부를 1920×1080·1366×768 CSS px로 두고 탐색기를 접었다. 실제 최대화 창은 브라우저 머리만큼 낮다. 시안 코드는 `spike/960-run-layout`(`5774a0a`)에만 있고 편집기 틀 1100 px 미만을 좁은 상태로 본다. 파형에는 C1_V·L1_A를 켰다. 어두운 테마, 변수가 많은 회로, 스윕·AC 스윕 보기, 서브회로 내부는 확인하지 않았다. 변수 표 안의 배치는 [#959](https://github.com/litzio/litzsim/issues/959)에서 정하므로 바꾸지 않았다. 좁은 파형 머리 도구는 [#719](https://github.com/litzio/litzsim/issues/719)에 있으며 436~924 px에서는 모든 도구가 보였다.
