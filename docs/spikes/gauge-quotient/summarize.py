"""Summarize all #276 calls from the three single-run logs."""
import argparse
from collections import Counter
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--zero-order", action="store_true",
                    help="use the control that opens the held-current winding")
parser.add_argument("logs", type=Path, nargs="+")
args = parser.parse_args()

def unique_difference(records):
    summary = {}
    for item in records:
        for entry in item[5].split(","):
            if entry == "-":
                continue
            name, delta = entry.split(":")
            count, maximum = summary.get(name, (0, 0.))
            summary[name] = count + 1, max(maximum, float(delta))
    return summary

for path in args.logs:
    boost = "boost" in path.name
    target = ("margin-zero-order" if args.zero_order else "margin") if boost else "positive"
    rows, touches, events = [], [], []
    for line in path.read_text(encoding="utf-8").splitlines():
        if "G276 audit " in line or "G276 condition " in line:
            print(line)
        if not line.startswith("G276 "):
            continue
        _, category, *fields = line.split()
        if category == "row":
            kind, time, left, a, b, c, onset, anchored, exact, replay, *reason = fields
            if kind != target:
                continue
            rows.append((time, left, a == "true", b == "true", c == "true",
                         onset == "true", anchored == "true", int(exact), int(replay), reason))
        elif category == "event":
            events.append(fields)
        elif category == "touch":
            touches.append((fields[0], int(fields[1])))

    starts = {event[1] for event in events if event[3] == "true"}
    def onset(row):
        # A zero-current diode already labeled closed at a PWM edge can
        # carry current immediately afterwards. Use the right-current germ.
        return row[9][7] != "-" if boost else row[0] in starts

    passed = [r for r in rows if all(r[2:5]) and not onset(r)]
    print(path, target, "N", len(rows), "A/B/C",
          [sum(r[j] for r in rows) for j in (2, 3, 4)],
          "onset", sum(map(onset, rows)), "union", len(rows) - len(passed))
    print("natural", len(events), "gauge", sum(e[2] == "true" for e in events),
          "onset", sum(e[3] == "true" for e in events))
    print("anchor / onset", Counter((r[6], onset(r)) for r in rows))
    print("onset with new label", sum(r[5] for r in rows if onset(r)))
    print("first/last onset seconds", (t[0], t[-1]) if
          (t := [r[0] for r in rows if onset(r)]) else ())
    reasons = Counter((r[2:5], tuple(r[9][:4]), r[9][7]) for r in rows)
    for pattern, count in reasons.most_common():
        print(count, *pattern)
    mismatches = [r[9] for r in rows if r[9][5] != "-"]
    print("record changes", len(mismatches), unique_difference(mismatches))
    print("node mismatch max", max(float(r[9][6]) for r in rows))
    print("example mismatch", next((r for r in rows if r[9][5] != "-"), None))
    print("eligible exact / all exact / eligible replay / all replay seconds",
          *(sum(r[j] for r in rs) / 1e9 for j, rs in
            ((7, passed), (7, rows), (8, passed), (8, rows))))
    eligible_times = {r[0] for r in passed}
    print("touch count / all seconds / eligible seconds", len(touches),
          sum(t for _, t in touches) / 1e9,
          sum(t for at, t in touches if at in eligible_times) / 1e9)
    print()
