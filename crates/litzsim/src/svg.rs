use litzsim_core::circuit::write_export;
use serde_json::{Value, json};
use std::path::Path;

pub const FONT: &str =
    "'Pretendard Variable', Pretendard, 'Noto Sans KR', 'Malgun Gothic', 'Segoe UI', sans-serif";

pub fn write(out: &Path, svg: &str) -> Result<(), Value> {
    write_export(out, svg.as_bytes())
        .map_err(|error| json!({"code":"ioError", "message":error.to_string()}))
}

pub fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\t' | '\r' | '\n' => escaped.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => escaped.push('\u{fffd}'),
            _ => escaped.push(c),
        }
    }
    escaped
}
