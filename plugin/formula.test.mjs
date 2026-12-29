import assert from "node:assert/strict";
import test from "node:test";
import { apply, call, root, send } from "./fixtures.mjs";
import {
  formulaCandidates, formulaProblem, isFormula, matchingCandidates, problemText, relatedVariables, variableGroups, wordAt,
} from "./formula.js";

const opened = () => call("inspect", { file: `${root}examples/buck-s-variables.litzsim` });

async function refuse(name, value) {
  const sheet = await opened();
  const { error } = await send("preview", { document: sheet.document, expectedRevision: sheet.revision,
    ops: [{ op: "setVariable", name, value }] });
  return formulaProblem(error, value, name);
}

test("a refused formula names its line, column and range from the core's reply", async () => {
  const multiline = "2*pi*10k\n  + 😀이득 * 3";
  const korean = await refuse("w", "2*pi*10k\n  + 이득 * 3");
  assert.equal("2*pi*10k\n  + 이득 * 3".slice(korean.start, korean.end), "이득");
  assert.equal(problemText(korean, "2*pi*10k\n  + 이득 * 3"), "2줄 5번째 글자 · 수식에 쓸 수 없는 글자입니다: 이득");
  assert.match(problemText({ message: "", start: multiline.indexOf("이득") }, multiline), /^2줄 6번째/, "an emoji counts as one");
  assert.deepEqual(await refuse("w", "sqrtt(Ki)"), { message: "‘sqrtt’ 함수가 없습니다.", start: 0, end: 5 });
  const missing = await refuse("w", "2*zz");
  assert.equal(problemText(missing, "2*zz"), "정의되지 않은 변수: zz");
  assert.equal("2*zz".slice(missing.start, missing.end), "zz");
  assert.deepEqual(await refuse("w", "(1 + Kp"), { message: "여는 괄호 (에 맞는 닫는 괄호 )가 없습니다.", start: 0, end: 1 });
  assert.match((await refuse("Kp", "2*Gc")).message, /^순환 참조입니다: .*Kp/);
  assert.equal("2*Gc".slice((await refuse("Kp", "2*Gc")).start), "Gc");
  // Division by zero has no position in the core's reply.
  assert.equal((await refuse("w", "1/0")).start, undefined);
});

test("the core keeps the definition path while the field identifies the failing instance", async () => {
  const variable = value => ({ op: "setVariable", name: "loadR", value });
  const block = (id, value) => ({ op: "setParameter", id, key: "loadR", value });
  let sheet = await call("inspect", { file: `${root}examples/buck.litzsim` });
  const refused = async path => {
    const { error } = await send("apply", { document: sheet.document, expectedRevision: sheet.revision, ops: [variable(0)] });
    assert.equal(error.path, path);
    assert.equal(error.reason, "domain");
    return formulaProblem(error, "0", "loadR").message;
  };
  sheet = await apply(sheet, [variable(2), { op: "setParameter", id: "R1", key: "resistance_ohm", value: "loadR" }]);
  const reason = "resistance_ohm must be positive";
  const path = "/parts/R1/parameters/resistance_ohm";
  assert.equal(await refused(path), reason);
  sheet = await apply(sheet, [{ op: "createSubcircuit", ids: ["C1", "R1"], name: "Load" }]);
  sheet = await apply(sheet, [{ op: "add", type: "subcircuit", definition: "Load", grid: [50, 30] }]);
  const detail = "/subcircuits/Load" + path;
  sheet = await apply(sheet, [block("X1", "loadR+1"), block("X2", "loadR")]);
  assert.equal(await refused(detail), "X2/R1 · " + reason);
  sheet = await apply(sheet, [block("X1", "loadR"), block("X2", "loadR+1")]);
  assert.equal(await refused(detail), "X1/R1 · " + reason);
  sheet = await apply(sheet, [{ op: "createSubcircuit", ids: ["X1", "X2"], name: "Outer" }]);
  assert.equal(await refused(detail), "X3/X1/R1 · " + reason);
  const multiple = formulaProblem({
    targetId: "X1/R1", relatedIds: ["X2/R1", "X3/R1", "X4/R1", "X5/R1"], message: "invalid",
  }, "0", "loadR");
  assert.equal(multiple.message, "X1/R1, X2/R1, X3/R1 외 2곳 · invalid");
});

test("an unknown reason keeps the core's text, and another formula's range is not used here", () => {
  const problem = { reason: "syntax", message: "New rule at byte 3", path: "/variables/a", expression: { reason: "futureReason", start: 2, end: 3 } };
  assert.deepEqual(formulaProblem(problem, "1+x", "a"), { message: "New rule at byte 3", start: 2, end: 3 });
  assert.equal(formulaProblem({ ...problem, path: "/variables/b" }, "1+x", "a").start, undefined);
  assert.equal(formulaProblem({ ...problem, path: "/subcircuits/Stage/variables/a" }, "1+x", "a").start, 2);
});

test("the name list comes from the core and refuses names that would close a loop", async () => {
  const { layout: { variables } } = await apply(await opened(), []);
  const catalog = await call("functions");
  const list = formulaCandidates(variables, "Kp", catalog);
  assert.deepEqual(list.filter(item => item.blocked).map(({ name }) => name), ["Gc"]);
  assert.equal(list.some(({ name }) => name === "Kp"), false);
  assert.equal(list.some(({ name }) => name === "inf"), false, "only the limits of a part can use inf");
  for (const { name, description } of [...catalog.functions, ...catalog.constants.filter(({ name }) => name !== "inf")]) {
    assert.notEqual(list.find(item => item.name === name).detail, description, name + "의 한국어 설명");
  }
  assert.equal(formulaCandidates({}, undefined, { functions: [{ name: "erf", signature: "erf(x)", description: "Error function" }] })[0].detail, "Error function");
  assert.deepEqual(matchingCandidates(list, "SQ").map(({ name }) => name), ["sqr", "sqrt"]);
  assert.deepEqual([wordAt("2*Ki", 4), wordAt("10k", 3), wordAt("a + ", 4)],
    [{ start: 2, word: "Ki" }, { start: 3, word: "" }, { start: 4, word: "" }]);
  assert.deepEqual([...relatedVariables(variables, "Gc")], [["Ki", "참조"], ["Kp", "참조"]]);
});

test("the list separates s-expressions, marks formulas and puts the closest search result first", async () => {
  const { layout: { variables } } = await apply(await opened(), [
    { op: "setVariable", name: "aKp", value: "100k" }, { op: "setVariable", name: "Gcx", value: "2*Kp" }]);
  assert.deepEqual(variableGroups(variables, "").map(({ kind, names }) => [kind, names]),
    [["number", ["aKp", "Gcx", "Ki", "Kp", "wc"]], ["transfer", ["Gc", "Gf"]]]);
  assert.deepEqual(variableGroups(variables, "kp")[0].names, ["Kp", "aKp"]);
  assert.equal(variableGroups(variables, "Gc")[0].names[0], "Gc", "an exact s-expression comes before a longer number name");
  assert.deepEqual(["aKp", "Gcx", "Kp", "Gc"].map(name => isFormula(variables[name])), [false, true, false, false]);
});
