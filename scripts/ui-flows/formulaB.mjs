// SPIKE #959 mockup B. Not a product flow.
import { mockupFlow } from "../formula-mockup.mjs";

export const feature = "수식 입력 시안 B (#959 스파이크)";
export const expected = "짧은 값 연속 입력, 긴 수식 여러 줄 편집, 자동 완성, 오류, s-수식 캡처";
export const files = ["plugin/variable-table.jsx", "plugin/formula-editor.jsx"];
export const run = mockupFlow("B");
