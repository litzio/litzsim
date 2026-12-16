use crate::circuit::{Circuit, Connections, Inspection, PinKind, SignalFlow, connections::Net};
use std::collections::BTreeMap;

/// One row of the signal index, stored on the resolved net itself. Keep
/// terminal order for graph walks and separate observers from actual inputs.
/// Validation rejects multiple outputs, including across joined labels.
#[derive(Default)]
pub(crate) struct SignalNet<'a> {
    pub output: Option<&'a str>,
    pub inputs: Vec<&'a str>,
    pub probes: Vec<&'a str>,
}

impl<'a> SignalNet<'a> {
    pub(in crate::circuit) fn add(&mut self, terminal: &'a str, kind: PinKind) {
        match kind {
            PinKind::SignalOutput => self.output = Some(terminal),
            PinKind::SignalInput => self.inputs.push(terminal),
            PinKind::VoltageProbe => self.probes.push(terminal),
            PinKind::Electrical | PinKind::NetLabel => {}
        }
    }

    pub fn is_signal(&self) -> bool {
        self.output.is_some() || !self.inputs.is_empty()
    }
}

impl<'a> Net<'a> {
    /// Preserve the first affected terminal for open-port and part-state
    /// diagnostics. With no output, a signal net contains only receivers.
    pub(in crate::circuit) fn undriven_receiver(&self) -> Option<&'a str> {
        if self.flow.output.is_some() {
            None
        } else if self.flow.inputs.is_empty() {
            self.flow.probes.first().copied()
        } else {
            self.terminals.first().copied()
        }
    }
}

impl<'a> Connections<'a> {
    pub(crate) fn flow(&self, terminal: &str) -> Option<&SignalNet<'a>> {
        Some(&self.nets[self.net_of(terminal)?].flow)
    }

    pub(crate) fn driver(&self, terminal: &str) -> Option<&'a str> {
        self.flow(terminal)?.output
    }

    /// AC selection and recording walk connected outputs in inspection order.
    /// Start with the symbol pins, which also check every drawn terminal.
    pub(in crate::circuit) fn driven_signals(
        &self,
        circuit: &Circuit,
    ) -> impl Iterator<Item = (&'a str, &SignalNet<'a>)> {
        circuit.pin_nets().into_iter().filter_map(|(pin, drawn)| {
            let flow = &self.resolved_net(drawn?)?.flow;
            let output = flow.output?;
            (pin == output).then_some((output, flow))
        })
    }

    pub(crate) fn signal_probes(&self) -> BTreeMap<&'a str, &'a str> {
        self.nets
            .iter()
            .filter(|(_, net)| net.flow.is_signal())
            .flat_map(|(&id, net)| {
                net.flow
                    .probes
                    .iter()
                    .map(move |pin| (pin.rsplit_once('.').unwrap().0, id))
            })
            .collect()
    }
}

impl Inspection<'_> {
    /// The inspection owns all terminal names, including disconnected pins.
    /// Report both kinds of receivers in terminal order, across label joins.
    pub fn signal_flow(&self) -> Vec<SignalFlow<'_>> {
        let mut nets = BTreeMap::<_, SignalNet>::new();
        let mut rows = Vec::new();
        for (terminal, &net) in &self.resolved_pin_nets {
            let kind = self
                .document
                .0
                .require_pin(terminal)
                .expect("validated terminal");
            if let Some(net) = net {
                nets.entry(net).or_default().add(terminal, kind);
            } else if kind == PinKind::SignalOutput {
                rows.push(SignalFlow {
                    from: terminal,
                    to: Vec::new(),
                    net: None,
                });
            }
        }
        for (net, flow) in nets {
            if let Some(from) = flow.output {
                let mut to = flow.inputs;
                to.extend(flow.probes);
                to.sort_unstable();
                rows.push(SignalFlow {
                    from,
                    to,
                    net: Some(net),
                });
            }
        }
        rows.sort_unstable_by_key(|row| row.from);
        rows
    }
}
