"""Reproduce CLLC PLECS representation and link diagnostics outside benchmark windows."""
import argparse
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from uuid import uuid4

from run_cllc import GRID, MODEL, SOURCE, RpcError, rpc, save_plecs_data, wait_for_benchmark

BASE = MODEL.read_text(encoding='ascii')
STRICT = dict(RelTol=1e-7, AbsTol=1e-9, MaxStep=2.5e-9)
TIGHT = dict(RelTol=1e-9, AbsTol=1e-11, MaxStep=1.25e-9)


def component(kind, name, params):
    return (f'    Component {{\n      Type {kind}\n      Name "{name}"\n      Show on\n'
            '      Position [50, 75]\n      Direction left\n      Flipped off\n'
            '      LabelPosition south\n' + parameters(params) + '    }\n')


def parameters(params):
    return ''.join(f'      Parameter {{\n        Variable "{k}"\n        Value "{v}"\n'
                   '        Show off\n      }\n' for k, v in params.items())


def with_component(model, block):
    return model.replace('    Connection {', block+'    Connection {', 1)


def connection(kind, left, lp, right, rp):
    return (f'    Connection {{\n      Type {kind}\n      SrcComponent "{left}"\n'
            f'      SrcTerminal {lp}\n      DstComponent "{right}"\n      DstTerminal {rp}\n    }}\n')


def with_connection(model, block):
    return model[:-6] + block + '  }\n}\n'


def voltage_source(model, kind, params):
    return re.sub(r'(      Type )DCVoltageSource(\n      Name "Bus"\n.*?LabelPosition south\n).*?(^    \}\n)',
                  lambda m: m[1] + kind + m[2] + parameters(params) + m[3], model, count=1, flags=re.S | re.M)


def exact_inputs():
    mosfet = re.sub(r'      Type Switch(\n      Name "Q[A-B][hl]".*?LabelPosition south\n)',
                    lambda m: '      Type Mosfet'+m[1]+parameters({'Ron':'0'}), BASE, flags=re.S)
    controlled = voltage_source(BASE, 'VoltageSource', {})
    controlled = with_component(controlled, component('Constant', 'Bus400', {'Value':'400','DataType':'10'}))
    controlled = with_connection(controlled, connection('Signal', 'Bus400', 1, 'Bus', 3))
    return {
        'ideal-auto': (BASE, dict(Solver='auto', **STRICT)),
        'ideal-radau': (BASE, dict(Solver='radau', **STRICT)),
        'ideal-discrete': (BASE, dict(Solver='discrete', FixedStep=2.5e-9)),
        'ideal-mosfet': (mosfet, dict(Solver='dopri', **STRICT)),
        'ideal-controlled': (controlled, dict(Solver='dopri', **STRICT)),
    }


def variant(kind):
    document = json.loads(SOURCE.read_text(encoding='utf-8'))
    if kind == 'rbus':
        document['parts']['Bus']['parameters']['internalResistance_ohm'] = 0.01
        model = BASE.replace('SrcComponent "Bus"\n      SrcTerminal 1',
                             'SrcComponent "Rbus"\n      SrcTerminal 2', 1)
        assert model != BASE
        model = with_component(model, component('Resistor', 'Rbus', {'R':'0.01'}))
        model = with_connection(model, connection('Wire', 'Bus', 1, 'Rbus', 1))
    else:
        document['parts']['Bus'] = {'type':'capacitor', 'parameters':{
            'capacitance_F':0.002, 'esr_ohm':0.0, 'initialVoltage_V':400.0}}
        model = voltage_source(BASE, 'Capacitor', {'C':'0.002', 'v_init':'400'})
    return model, document


def run(work, case, model, config, product):
    with TemporaryDirectory(dir=work) as tmp:
        name = f'cllc_{case.replace("-", "_")}_{uuid4().hex}'
        path = Path(tmp) / f'{name}.plecs'
        path.write_text(model.replace(f'Name "{MODEL.stem}"', f'Name "{name}"', 1), encoding='ascii')
        rpc('plecs.load', str(path))
        try:
            result = rpc('plecs.simulate', name, {'SolverOpts': {'Timeout':90, **config,
                'OutputTimes': GRID.tolist(), 'OutputTimesOption':'specified' if product else 'additional'}})
        except RpcError as error:
            error = str(error).replace(name, 'CLLC')
            print(case, next(iter(error.splitlines())), flush=True)
            (work / f'{case}.json').write_text(json.dumps({'error': error}, indent=2), encoding='utf-8')
        else:
            save_plecs_data(work / case, result)
            print(case, len(result['Time']), result['Time'][-1], flush=True)
        finally:
            rpc('plecs.close', name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('case', choices=('exact', 'rbus', 'clink'))
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--lock-wait', type=float, default=120)
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if args.case == 'exact':
        cases = exact_inputs()
    else:
        model, document = variant(args.case)
        (work / f'cllc_{args.case}.litzsim').write_text(json.dumps(document, indent=2)+'\n', encoding='utf-8')
        (work / f'cllc_{args.case}.plecs').write_text(model, encoding='ascii')
        zc = model.replace('ZCStepSize "1e-9"', 'ZCStepSize "1e-12"')
        matrix = model.replace('  CircuitModel', '  ExtendedMatrixPrecision "1"\n  CircuitModel', 1)
        cases = {f'{args.case}-{label}': (model, dict(Solver='dopri', **opts))
                 for label, opts in [('strict', STRICT), ('tighter', TIGHT), ('product', {})]}
        for prefix, diagnostic in [('zc', zc), ('matrix', matrix)]:
            for label, opts in [('strict', STRICT), ('tighter', TIGHT)]:
                cases[f'{args.case}-{prefix}-{label}'] = diagnostic, dict(Solver='dopri', **opts)
        cases[f'{args.case}-radau'] = zc, dict(Solver='radau', **TIGHT)
        if args.case == 'clink':
            cases['clink-smaller-strict'] = model, {**STRICT, 'Solver': 'dopri', 'MaxStep': 0.125e-9}
            cases['clink-smaller-tighter'] = model, {**TIGHT, 'Solver': 'dopri', 'MaxStep': 0.0625e-9}
    for case, (model, config) in cases.items():
        wait_for_benchmark(args.lock_wait)
        run(work, case, model, config, case.endswith('-product'))


if __name__ == '__main__':
    main()
