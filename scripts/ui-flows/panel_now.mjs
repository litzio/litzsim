// SPIKE #959 variable view mockup "now". Not a product flow.
import { panelFlow } from "../panel-mockup.mjs";

export const feature = "변수 화면 시안 now (#959 스파이크)";
export const expected = "변수 5개 추가, 긴 수식, 값 바꿔 세 번 실행, 사용처, 관련 변수를 같은 회로로 찍고 센다";
export const files = ["plugin/variable-panel-spike.jsx", "plugin/variable-table.jsx", "plugin/editor.jsx"];
export const run = panelFlow("now");
