"""Check the CLLC ESR reference convergence and score the audit ladder."""
import argparse
import json
from pathlib import Path

import numpy as np

from run_cllc import STEPS_NS, STOP, store


SCALES = {"primaryPeak_A": 20, "primaryRms_A": 20, "secondaryRms_A": 20,
          "magnetizingPeak_A": 20, "chargePower_W": 4000}
MAX_EDGE_BRACKET_S = 1e-15
EVENT_FIELDS = (
    ("zvs", ("gate_s", "device"), "contact_s"),
    ("receiverRailTransitions", ("leftRail", "rightRail"), "time_s"),
)


def reference_events(path):
    with np.load(path) as source:
        time, values = source["time"], source["values"]
    rectifiers = values[9:13].T
    diode_modes = values[13:17]
    vds = values[5:9] + values[20:24]  # 1 ohm ESR at each Coss terminal.
    rail = {(1, 0, 0, 1): 1, (0, 1, 1, 0): -1, (0, 0, 0, 0): 0}

    def bracket(row):
        if time[row] - time[row - 1] > MAX_EDGE_BRACKET_S:
            raise ValueError(f"Missing native event sides in {path.name} at {time[row]:.12g} s")
        return float(time[row])

    receiver = []
    for row in np.flatnonzero(np.any(np.diff(rectifiers, axis=0), axis=1)) + 1:
        if 0 < time[row] < STOP:
            receiver.append({"time_s": bracket(row), "leftRail": rail[tuple(rectifiers[row - 1])],
                             "rightRail": rail[tuple(rectifiers[row])]})
    zvs = []
    for half in range(4):
        start, gate = half * 5e-6, half * 5e-6 + 200e-9
        gate_signal = values[18 if half % 2 == 0 else 17]
        gate_rows = np.flatnonzero((np.diff(gate_signal) == 1)
                                  & (np.abs(time[1:] - gate) <= MAX_EDGE_BRACKET_S)) + 1
        if len(gate_rows) != 1:
            raise ValueError(f"Missing gate transition in {path.name} at {gate:.12g} s")
        end = int(gate_rows[0]) - 1
        bracket(end + 1)
        targets = (("Al", 1), ("Bh", 2)) if half % 2 == 0 else (("Ah", 0), ("Bl", 3))
        for device, index in targets:
            on = diode_modes[index] == 1
            first = end
            if on[end]:
                while first and time[first - 1] >= start and on[first - 1]:
                    first -= 1
            contact = bracket(first) if first and on[first] and not on[first - 1] else None
            zvs.append({"gate_s": gate, "device": device, "gateMinus_V": float(vds[index, end]),
                        "gateMinusBodyOn": bool(on[end]), "contact_s": contact})
    return {"zvs": zvs, "receiverRailTransitions": receiver}


def event_sequence(solution):
    events = sorted(
        (entry[coordinate], (key, *(entry[label] for label in labels)))
        for key, labels, coordinate in EVENT_FIELDS
        for entry in solution[key]
        if entry.get(coordinate) is not None
    )
    groups = []
    for time, label in events:
        if not groups or time - groups[-1][0] > MAX_EDGE_BRACKET_S:
            groups.append((time, []))
        groups[-1][1].append(label)
    return [sorted(labels) for _, labels in groups]


def score(actual, reference, fraction=1):
    if actual.get("error"):
        return {"passed": False, "error": actual["error"]}
    errors = {name: abs(actual[name] - reference[name]) /
              (0.01 * max(abs(reference[name]), scale if abs(reference[name]) < 0.01 * scale else 0))
              for name, scale in SCALES.items()}
    event_errors = []
    matched = event_sequence(actual) == event_sequence(reference)
    for key, labels, coordinate in EVENT_FIELDS:
        a, b = actual[key], reference[key]
        if len(a) != len(b):
            matched = False
            continue
        for left, right in zip(a, b):
            if (any(left.get(label) != right.get(label) for label in labels)
                    or left.get(coordinate) is None or right.get(coordinate) is None):
                matched = False
                continue
            event_errors.append(abs(left[coordinate] - right[coordinate]) * 1e9)
    zvs = len(actual["zvs"]) == 8 and all(
        entry.get("contact_s") is not None and entry.get("gateMinusBodyOn")
        and abs(entry["gateMinus_V"]) <= 4e-6 for entry in actual["zvs"]
    )
    max_event_ns = max(event_errors, default=None)
    passed = (actual["settled"] and actual["chargePower_W"] > 0 and matched and zvs
              and max_event_ns is not None and max_event_ns <= 2.5 * fraction
              and max(errors.values()) <= fraction and actual.get("l1", {"passed": True})["passed"])
    return {"passed": passed, "eventSequenceMatches": matched, "zvs": zvs,
            "maxEventDifference_ns": max_event_ns, "metricFractionOfLimit": errors}


def read_result(path):
    return json.loads(path.read_text(encoding="utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("ladder", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    solutions = {}
    for label in ("strict", "tighter", "product"):
        solution = read_result(args.reference / f"{label}.json")
        native = "product-native" if label == "product" else label
        solutions[label] = {**solution, **reference_events(args.reference / f"{native}.npz")}
    reference = solutions["tighter"]
    convergence = score(solutions["strict"], reference, fraction=0.1)
    convergence["passed"] &= score(reference, reference)["passed"]
    product = score(solutions["product"], reference)
    ladder_results = {}
    for path in sorted(args.ladder.glob("*.json")):
        result = read_result(path)
        ladder_results[path.stem] = {**result, "l3": score(result, reference)}
    qualified = {result["applied_s"] for name, result in ladder_results.items()
                 if name.startswith("trapezoidal-") and result["l3"]["passed"]}
    expected = 2 * len(STEPS_NS)
    h_star = None
    if convergence["passed"] and len(ladder_results) == expected:
        h_star = max((step for step in qualified if step / 2 in qualified), default=None)
    store(args.output, {"convergence": convergence, "product": product, "reference": solutions,
                        "ladder": ladder_results, "hStar_s": h_star})
    print(f"Reference convergence {convergence['passed']}; product L3 {product['passed']}; "
          f"h* {h_star}; ladder reports {len(ladder_results)}/{expected}")


if __name__ == "__main__":
    main()
