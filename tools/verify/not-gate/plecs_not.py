"""Check the PLECS 5.0 Logical Operator NOT truth values over localhost RPC (#344).

A constant vector feeds a NOT (Operator 6, one input) whose output goes to
output port 1. PLECS must already be running with its RPC server on port 1080.

    python tools/verify/not-gate/plecs_not.py
"""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import Request, urlopen
from uuid import uuid4

INPUTS = "[-2 -0.5 -1e-300 0 1e-300 0.5 1 2 -0]"
MODEL = """Plecs {
  Name "NAME"
  Version "5.0"
  CircuitModel "ContStateSpace"
  StartTime "0"
  TimeSpan "1e-3"
  Solver "dopri"
  MaxStep "1e-4"
  InitStep "-1"
  FixedStep "1e-05"
  Refine "1"
  TurnOnThreshold "0"
  ZCStepSize "1e-9"
  RelTol "1e-3"
  AbsTol "-1"
  InitialState "1"
  Terminal {
    Type Output
    Index "1"
  }
  Schematic {
    Component {
      Type Constant
      Name "C"
      Show on
      Position [50, 50]
      Direction right
      Flipped off
      LabelPosition south
      Frame [-10, -10; 10, 10]
      Parameter {
        Variable "Value"
        Value "INPUTS"
        Show off
      }
      Parameter {
        Variable "DataType"
        Value "10"
        Show off
      }
    }
    Component {
      Type LogicalOperator
      Name "NOT"
      Show on
      Position [120, 50]
      Direction right
      Flipped off
      LabelPosition south
      Parameter {
        Variable "Operator"
        Value "6"
        Show off
      }
      Parameter {
        Variable "Inputs"
        Value "1"
        Show off
      }
    }
    Component {
      Type Output
      Name "y"
      Show on
      Position [200, 50]
      Direction right
      Flipped off
      LabelPosition south
      Parameter {
        Variable "Index"
        Value "1"
        Show off
      }
      Parameter {
        Variable "Width"
        Value "-1"
        Show off
      }
    }
    Connection {
      Type Signal
      SrcComponent "C"
      SrcTerminal 1
      DstComponent "NOT"
      DstTerminal 2
    }
    Connection {
      Type Signal
      SrcComponent "NOT"
      SrcTerminal 1
      DstComponent "y"
      DstTerminal 1
    }
  }
}"""


def rpc(method, *params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    request = Request("http://localhost:1080", data=body.encode("utf-8"),
                      headers={"Content-Type": "application/json"})
    with urlopen(request, timeout=60) as response:
        message = json.load(response)
    if "error" in message:
        raise RuntimeError(message["error"]["message"])
    return message["result"]


def main():
    # The unique name prevents addressing a model from another session.
    name = "litzsim_344_not_" + uuid4().hex
    with TemporaryDirectory() as folder:
        model = Path(folder) / (name + ".plecs")
        model.write_text(MODEL.replace("NAME", name).replace("INPUTS", INPUTS), encoding="ascii")
        rpc("plecs.load", str(model))
        try:
            result = rpc("plecs.simulate", name, {"SolverOpts": {
                "OutputTimes": [0, 5e-4, 1e-3], "OutputTimesOption": "specified"}})
        finally:
            rpc("plecs.close", name)
    inputs = INPUTS.strip("[]").split()
    for value, outputs in zip(inputs, result["Values"]):
        print(f"{value:>8} -> {outputs}")


if __name__ == "__main__":
    main()
