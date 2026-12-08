//! Experimental straightening by small, individually verified moves.

use super::{GRID_PITCH, Layout, Pin, Symbol, layout, lead_direction};
use crate::circuit::{Document, Error};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const MAX_SHIFT: i64 = 2;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TidyResult {
    document: Value,
    elapsed_micros: u128,
    moved_count: usize,
    move_distance_grid: u64,
    tried_count: usize,
}

pub fn tidy_straighten(bytes: &[u8]) -> Result<TidyResult, Error> {
    let start = Instant::now();
    let mut current = Document::from_bytes(bytes)?;
    // Retain source fields that the normal document writer can canonicalize.
    let mut source: Value = serde_json::from_slice(bytes)
        .map_err(|error| Error::new("invalidCircuit", error.to_string()))?;
    let movable: Vec<_> = current
        .layout_parts()
        .filter(|part| {
            let pins = current.circuit().parts[part.id].pins();
            part.kind == "label" || (!pins.is_empty() && pins.iter().all(|pin| pin.2.is_signal()))
        })
        .map(|part| part.id.to_owned())
        .collect();
    let mut remaining = movable.iter();
    let mut moved_count = 0;
    let mut move_distance_grid = 0;
    let mut tried_count = 0;

    loop {
        let before = layout(&current)?;
        let mut accepted = None;
        'part: for id in remaining.by_ref() {
            for (axis, shift) in candidates(&before, id) {
                let symbol = before
                    .symbols
                    .iter()
                    .find(|symbol| symbol.id == id)
                    .unwrap();
                let mut grid = symbol.center.map(|coord| coord / GRID_PITCH);
                grid[axis] += shift;
                if i32::try_from(grid[axis]).is_err() {
                    continue;
                }

                let mut trial = source.clone();
                if trial["layout"].get(id).is_none() {
                    trial["layout"][id] = json!({"x": 0, "y": 0});
                }
                trial["layout"][id][["x", "y"][axis]] = grid[axis].into();
                if let Some(bends) = trial.get_mut("bends").and_then(Value::as_object_mut) {
                    bends.retain(|pin, _| pin.split_once('.').is_none_or(|(part, _)| part != id));
                }
                let candidate_bytes =
                    serde_json::to_vec(&trial).expect("a parsed JSON value can be serialized");
                let candidate = Document::from_bytes(&candidate_bytes)?;
                let after = layout(&candidate)?;
                tried_count += 1;
                if improves(&before, &after) {
                    accepted = Some((candidate, trial, shift.unsigned_abs()));
                    break 'part;
                }
            }
        }

        let Some((candidate, trial, distance)) = accepted else {
            break;
        };
        current = candidate;
        source = trial;
        moved_count += 1;
        move_distance_grid += distance;
    }

    Ok(TidyResult {
        document: source,
        elapsed_micros: start.elapsed().as_micros(),
        moved_count,
        move_distance_grid,
        tried_count,
    })
}

fn candidates(sheet: &Layout<'_>, id: &str) -> Vec<(usize, i64)> {
    let symbols: BTreeMap<_, _> = sheet.symbols.iter().map(|s| (s.id, s)).collect();
    let endpoints: BTreeSet<_> = sheet
        .segments
        .iter()
        .flat_map(|s| [(s.net_id, s.from), (s.net_id, s.to)])
        .collect();
    let routed: Vec<_> = sheet
        .pins
        .values()
        .filter(|pin| {
            pin.net_id
                .is_some_and(|net| endpoints.contains(&(net, pin.at)))
        })
        .collect();
    let mut shifts = BTreeSet::new();
    for pin in routed.iter().filter(|pin| pin.part_id == id) {
        let axis = wire_axis(symbols[id], pin);
        for peer in routed
            .iter()
            .filter(|peer| peer.part_id != id && peer.net_id == pin.net_id)
        {
            if wire_axis(symbols[peer.part_id], peer) != axis || peer.at[axis] == pin.at[axis] {
                continue;
            }
            let cross = 1 - axis;
            let offset = (peer.at[cross] - pin.at[cross]) / GRID_PITCH;
            if (1..=MAX_SHIFT).contains(&offset.abs()) {
                shifts.insert((offset.abs(), cross, offset));
            }
        }
    }
    shifts
        .into_iter()
        .map(|(_, axis, offset)| (axis, offset))
        .collect()
}

fn wire_axis(symbol: &Symbol<'_>, pin: &Pin<'_>) -> usize {
    if symbol.kind == "label" {
        // The tag's long axis is perpendicular to its flat connection face.
        usize::from(symbol.rotation % 180 != 0)
    } else {
        usize::from(lead_direction(symbol, pin.at)[1] != 0)
    }
}

fn improves(before: &Layout<'_>, after: &Layout<'_>) -> bool {
    let a = &before.quality;
    let b = &after.quality;
    b.crossing_count <= a.crossing_count
        && b.bend_count <= a.bend_count
        && b.wire_length_grid <= a.wire_length_grid
        && b.overlap_count <= a.overlap_count
        && b.wire_through_symbol_count <= a.wire_through_symbol_count
        && b.net_label_count == a.net_label_count
        && after.issues.len() <= before.issues.len()
        && (b.bend_count < a.bend_count || b.wire_length_grid < a.wire_length_grid)
        && {
            let previous = issue_counts(before);
            issue_counts(after)
                .iter()
                .all(|(key, &count)| previous.get(key).is_some_and(|&old| count <= old))
        }
}

fn issue_counts<'a>(
    sheet: &'a Layout<'_>,
) -> BTreeMap<(&'static str, [(&'static str, &'a str); 2]), usize> {
    let mut counts = BTreeMap::new();
    for issue in &sheet.issues {
        let mut targets = issue
            .targets
            .each_ref()
            .map(|target| (target.kind, target.id.as_str()));
        targets.sort_unstable();
        *counts.entry((issue.code, targets)).or_default() += 1;
    }
    counts
}
