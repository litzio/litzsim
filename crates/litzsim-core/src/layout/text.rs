//! The typeface of schematic text. The core sizes every label box from the widths of this
//! font, and an exported picture carries the font file so that it draws the same glyphs.

mod metrics;

/// The family name of [`FONT_WOFF2`]. Pretendard reserves its own name for the unmodified font.
pub const FONT_FAMILY: &str = "LitzSim Schematic Sans";

/// Pretendard Variable 1.3.9 cut to the characters the core writes and to the weights 400–700,
/// with the capital I that differs from a lowercase l. `tools/schematic/font.py` makes it.
pub const FONT_WOFF2: &[u8] = include_bytes!("text/litzsim-schematic-sans.woff2");

/// The width of one line in scene units, kerning included.
///
/// A character outside the font counts one em: no Hangul syllable or CJK ideograph of the
/// fallback fonts is wider, so the box still holds what a screen draws.
pub(super) fn width(text: &str, font_size: i64, weight: u16) -> f64 {
    let column = metrics::WEIGHTS
        .iter()
        .position(|&measured| measured == weight)
        .expect("a measured weight");
    let advance = |c: char| {
        metrics::ADVANCES
            .binary_search_by_key(&c, |&(measured, _)| measured)
            .map_or(metrics::UNITS_PER_EM, |index| {
                metrics::ADVANCES[index].1[column].into()
            })
    };
    let kerning = |pair: (char, char)| {
        metrics::PAIRS
            .binary_search_by_key(&pair, |&(measured, _)| measured)
            .map_or(0, |index| i64::from(metrics::PAIRS[index].1[column]))
    };
    let units: i64 = text.chars().map(advance).sum::<i64>()
        + text
            .chars()
            .zip(text.chars().skip(1))
            .map(kerning)
            .sum::<i64>();
    (units * font_size) as f64 / metrics::UNITS_PER_EM as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn table_and_font_come_from_one_run() {
        assert_eq!(
            format!("{:x}", Sha256::digest(FONT_WOFF2)),
            metrics::FONT_SHA256,
            "rerun tools/schematic/font.py: the width table was not measured from this font file"
        );
        assert_eq!(&FONT_WOFF2[..4], b"wOF2");
        assert!(metrics::ADVANCES.is_sorted_by_key(|&(c, _)| c));
        assert!(metrics::PAIRS.is_sorted_by_key(|&(pair, _)| pair));
    }

    #[test]
    fn widths_follow_the_glyphs_and_their_kerning() {
        // Pretendard semibold 16 as HarfBuzz shapes the font file, to a hundredth of a unit.
        for (text, expected) in [
            ("Iref", 27.66),
            ("PI_V", 34.52),
            ("vlink", 34.68),
            ("Cmp3H", 56.36),
            ("WWWW", 62.16),
            ("llll", 15.59),
            // Kerning draws A and V together: the advances alone add up to 64.5.
            ("AVATAR", 59.17),
        ] {
            assert!(
                (width(text, 16, 600) - expected).abs() < 0.006,
                "{text}: {}",
                width(text, 16, 600)
            );
        }
        assert!(width("WWWW", 16, 600) > 3.9 * width("llll", 16, 600));
        assert_eq!(width("", 14, 400), 0.0);
        // Each weight has its own advances.
        assert!(width("Iref", 16, 400) < width("Iref", 16, 600));
        assert!(width("Iref", 16, 600) < width("Iref", 16, 700));
        // Outside the font: one em each, without kerning.
        assert_eq!(width("전압", 14, 400), 28.0);
        assert_eq!(width("A∿", 16, 400), width("A", 16, 400) + 16.0);
    }

    #[test]
    fn the_font_draws_every_character_the_core_writes() {
        let measured = |c: char| {
            metrics::ADVANCES
                .binary_search_by_key(&c, |&(m, _)| m)
                .is_ok()
        };
        // Unit prefixes and units, the signs of value texts, terminal names and polarity.
        for c in "pnµmkMG ΩHFVRMSzs°→@–·/+-[],:^()._0123456789einf αβθφ −".chars() {
            assert!(measured(c), "{c:?}");
        }
        assert!((' '..='~').all(measured));
    }
}
