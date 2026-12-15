"""Compare both normalized EDF paths with the tank Jacobian (NumPy and SciPy)."""

import argparse
import json
import subprocess
from pathlib import Path

import numpy as np
from scipy.optimize import root


def tank(state, frequency, bus):
    # Complex peak phasors. Secondary current is positive toward the rectifier.
    i1, i2, v1, v2 = state[:4] + 1j*state[4:]
    n = .9
    inductance = 1e-6*np.array([[110, -100/n], [-100/n, 10+100/n**2]])
    drive = 4/np.pi*np.array([bus, -400*i2/abs(i2)])
    voltage = drive - .6*np.array([i1, i2]) - [v1, v2]
    rates = np.r_[np.linalg.solve(inductance, voltage), np.array([i1, i2])/400e-9]
    rates -= 2j*np.pi*frequency*np.array([i1, i2, v1, v2])
    return np.r_[rates.real, rates.imag]


def charge(x):
    return 2/np.pi*np.hypot(x[1], x[5])


def linearize():
    def residual(z):
        return np.r_[tank(z[:8], z[-1]*1e5, 400)/1e7, charge(z)-6]

    solution = root(residual, [10, 9, 0, 0, -10, -1, -40, -40, 1.09], tol=1e-12)
    if not solution.success:
        raise RuntimeError(solution.message)
    x = solution.x[:8]
    f = solution.x[-1]*1e5

    def jacobian(fun):
        return np.array([(fun(x+h)-fun(x-h))/2e-5 for h in 1e-5*np.eye(8)]).T

    a = jacobian(lambda z: tank(z, f, 400))
    b = np.column_stack([tank(x, f+1, 400)-tank(x, f-1, 400),
                         tank(x, f, 401)-tank(x, f, 399)])/2
    return f, a, b, jacobian(charge)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=Path("target/release/litzsim"))
    args = parser.parse_args()
    # Use the same expanded coefficients as the solver, including the sum of modes.
    result = subprocess.check_output([
        args.cli.resolve(), "inspect", "examples/cllc-edf.litzsim", "--json",
        "--in", "CLLC", "--only", "transferFunctions",
    ])
    paths = json.loads(result)["transferFunctions"]
    f, a, b, c = linearize()
    dc = c @ np.linalg.solve(-a, b)
    print("Uncalibrated 6 A equilibrium (Hz), gains (A/Hz, A/V)", f, dc)
    # Compare each eighth-order response directly with C(sI-A)^(-1)B.
    s = 1j*np.r_[0, np.logspace(0, 8, 1001)]
    reference = c @ np.linalg.solve(s[:, None, None]*np.eye(8) - a, b)
    for column, name in enumerate(["FreqPath", "VoltPath"]):
        p = paths[name]
        if p["order"] != 8:
            raise ValueError(f"{name}: expected order 8")
        response = np.polyval(p["numerator"], s)/np.polyval(p["denominator"], s)
        error = np.abs(response - reference[:, column]/dc[column])
        print(name, "max absolute error", error.max())


if __name__ == "__main__":
    main()
