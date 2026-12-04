
"""Analyze #257's exact per-call trace for the bridge+boost fixture."""
from collections import Counter
from fractions import Fraction
from itertools import combinations
import json
from pathlib import Path
from statistics import median
import sys


def labels(items):
    return tuple(tuple(x) for x in items)


def structure(search):
    # Freeze i_L, v_C and VAC at the instant. The inductor then has no
    # small-signal conductance, and RO is in parallel with the held capacitor.
    ports = {name: (p, n, branch, sign) for name, p, n, branch, sign in search["ports"]}
    mode = dict(search["selected"])
    values = list(map(Fraction, search["exact_values"]))
    assert set(ports) <= {"D1", "D2", "D3", "D4", "DB", "QB"}
    voltage = lambda node: Fraction(0) if node is None else values[node]
    assert ports["D3"][0] == ports["D4"][0] is None
    edges = [(ports["D1"][0], ports["D2"][0]), (ports["DB"][1], None)]
    if "QB" not in ports:
        assert mode["QB"] & 2
        edges.append((ports["DB"][0], None))
    ties = set(search["zero_ties"])
    nodes = {n for p, q, _, _ in ports.values() for n in (p, q)} | {None}

    def components(open_ports, close_ties=False):
        groups = [{n} for n in nodes]
        for p, n in edges + [(p, n) for d, (p, n, _, _) in ports.items()
                              if (mode[d] & 1 or (close_ties and d in ties)) and d not in open_ports]:
            a = next(g for g in groups if p in g)
            b = next(g for g in groups if n in g)
            if a is not b:
                a.update(b)
                groups.remove(b)
        return groups

    def crossing(open_ports):
        groups = components(open_ports)
        return tuple(sorted(d for d in open_ports
                            if not any({ports[d][0], ports[d][1]} <= g for g in groups)))

    # If a port crosses components, its current is constrained by component
    # KCL and its voltage depends on a floating potential. Otherwise the voltage
    # response vanishes exactly and M=0, including every principal minor.
    crosses = crossing(ties)
    search_crosses = crossing(set(search["switches"]))
    rank = len(components(ties)) - len(components(set(), close_ties=True))
    if not crosses:
        assert ties  # the zero matrix has at least one dimension in this case
    for d, (p, n, branch, sign) in ports.items():
        i, w = sign * values[branch], sign * (voltage(n) - voltage(p))
        assert i >= 0 and w >= 0 and i * w == 0, (d, i, w)
        assert (i == w == 0) == (d in ties)
    floating = [g for g in components(ties) if None not in g]
    witness = None
    tied_witness = None
    # Opening zero-current ties preserves KCL. Translating a resulting
    # component preserves the electrical equations. Test both directions
    # and every subset of floating components against exact diode slacks.
    for count in range(1, len(floating) + 1):
        for subset in combinations(floating, count):
            moved = set.union(*subset)
            for direction in (-1, 1):
                epsilon = Fraction(1)
                changed_ports = []
                for d, (p, n, _, sign) in ports.items():
                    delta = sign * direction * (int(n in moved) - int(p in moved))
                    base = sign * (voltage(n) - voltage(p))
                    if delta:
                        changed_ports.append(d)
                    if delta < 0:
                        epsilon = min(epsilon, base / (-2 * delta))
                if epsilon > 0 and changed_ports:
                    witness = (sorted(moved), str(direction * epsilon), sorted(changed_ports))
                    if ties.intersection(changed_ports):
                        tied_witness = witness
    return crosses, search_crosses, witness, tied_witness, (len(ties), rank)


def main(path):
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    pairs = [(rows[i-1], r) for i, r in enumerate(rows) if "margin" in r]
    assert sum("search" in r for r in rows) == len(pairs)
    assert all(s["search"] == m["margin"] for s, m in pairs)
    dep = [r for r in rows if "departure" in r]
    combinations_count = Counter((tuple(s["zero_ties"]), labels(m["before"]), labels(m["after"])) for s,m in pairs)
    repeat_context = Counter((tuple(s["zero_ties"]), labels(m["before"])) for s,m in pairs)
    transitions = Counter((tuple(s["zero_ties"]),
                  tuple((k, v, dict(m["after"])[k]) for k,v in m["before"] if v != dict(m["after"])[k]))
                 for s,m in pairs)
    print("counts", len(pairs), len(dep))
    print("distinct triples", len(combinations_count), "sizes", sorted(combinations_count.values(), reverse=True))
    print("repeat context sizes", sorted(repeat_context.values(), reverse=True))
    print("transitions", transitions)
    for name in ("k", "walk", "exact_solves", "reuses", "initial_valid", "sharing", "unique_potential"):
        print(name, Counter(s[name] for s,_ in pairs))
    print("actual zero k", Counter(len(s["zero_ties"]) for s,_ in pairs))
    print("accepted labels", Counter(len(s["valid_labels"]) for s,_ in pairs))
    print("topologies", Counter((tuple(s["zero_ties"]), s["k"]) for s,_ in pairs))
    for name in ("changed", "generated_order", "decisive_order", "initial_negative_order", "exact_attempts"):
        print(name, Counter(r[name] for r in dep))
    for name, part in (("search", [s for s,_ in pairs]), ("margin", [m for _,m in pairs]), ("departure", dep)):
        times = [r["seconds"] for r in part]
        print(name, "seconds", sum(times), "min/median/max", min(times), median(times), max(times))
    tests = [structure(s) for s,_ in pairs]
    print("zero-tie crossing", Counter(t[0] for t in tests))
    print("search-width crossing", Counter(t[1] for t in tests))
    print("incidence width/rank", Counter(t[4] for t in tests))
    print("witness count", sum(t[2] is not None for t in tests))
    print("witness changes tied slack", sum(t[3] is not None for t in tests))
    if sample := next(((s["search"], t) for (s,_), t in zip(pairs, tests) if t[2]), None):
        print("first witness", sample)
    print("matrix zero counts with order-zero tied ports", sum(not t[0] for t in tests))
    print("empty search width", sum(not s["switches"] for s,_ in pairs))
    for width in sorted({s["k"] for s,_ in pairs}):
        seconds = [s["seconds"] for s,_ in pairs if s["k"] == width]
        print("search seconds by width", width, sum(seconds), min(seconds), median(seconds), max(seconds))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
