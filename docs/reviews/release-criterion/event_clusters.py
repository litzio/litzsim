"""Compare certified transition records at the L2 time resolution."""

CLUSTER_GAP_S = 0.25e-12


def clusters(events):
    """Return (first time, final direction per key) for each chain of events."""
    groups = []
    previous = None
    for time, changes in sorted(events, key=lambda event: event[0]):
        if previous is None or time - previous > CLUSTER_GAP_S:
            groups.append((time, {}))
        groups[-1][1].update(changes)
        previous = time
    return groups


def compare_clusters(actual, reference):
    if [changes for _, changes in actual] != [changes for _, changes in reference]:
        return False, None
    return True, max((abs(a - b) for (a, _), (b, _) in zip(actual, reference)), default=None)


def trace_clusters(path):
    events = []
    previous = None
    for line in path.read_text(encoding="utf-8").splitlines():
        time, *fields = line.split(",")
        states = {(device, field): int(value)
                  for item in fields
                  for device, gate, mode in [item.split(":")]
                  for field, value in [("gate", gate), ("mode", mode)]}
        if previous is not None:
            if states.keys() != previous.keys():
                raise ValueError("switch and gate trace changed its device inventory")
            events.append((float(time), {k: v for k, v in states.items() if previous[k] != v}))
        previous = states
    return clusters(events)
