//! Shared agent-friendly CLI output formatting (`--compact`, `--fields`, TSV).

use std::io::Write;

use serde::Serialize;
use serde_json::{Map, Value};

use super::CliError;
use super::format::{Align, render_table};

/// Cross-cutting output controls parsed from global `Cli` flags.
#[derive(Debug, Clone, Default)]
pub(super) struct OutputOptions {
    /// Emit single-line minified JSON (with `--json`) or tight TSV (in text mode).
    pub compact: bool,
    /// Optional comma-separated key projection applied to JSON output.
    pub fields: Vec<String>,
}

impl OutputOptions {
    pub fn from_cli(compact: bool, fields: Option<&str>) -> Self {
        let parsed_fields = fields
            .map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            compact,
            fields: parsed_fields,
        }
    }

    pub fn format_json<T: Serialize + ?Sized>(&self, value: &T) -> Result<String, CliError> {
        let ser_raw = |v: &Value| {
            Ok::<_, CliError>(if self.compact {
                serde_json::to_string(v)?
            } else {
                serde_json::to_string_pretty(v)?
            })
        };
        if self.fields.is_empty() {
            return Ok(if self.compact {
                serde_json::to_string(value)?
            } else {
                serde_json::to_string_pretty(value)?
            });
        }
        ser_raw(&project_json_fields(
            serde_json::to_value(value)?,
            &self.fields,
        ))
    }

    pub fn write_json<W: Write, T: Serialize + ?Sized>(
        &self,
        out: &mut W,
        value: &T,
    ) -> Result<(), CliError> {
        writeln!(out, "{}", self.format_json(value)?)?;
        Ok(())
    }

    pub fn render_table_or_tsv(
        &self,
        headers: &[&str],
        alignments: &[Align],
        rows: &[Vec<String>],
    ) -> String {
        if self.compact {
            render_tsv(headers, rows)
        } else {
            render_table(headers, alignments, rows)
        }
    }
}

/// Renders a tight tab-separated table with header row (no padding or ASCII rules).
pub(super) fn render_tsv(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for (i, h) in headers.iter().enumerate() {
        if i > 0 {
            out.push('\t');
        }
        out.push_str(&sanitize_tsv_cell(h));
    }
    out.push('\n');
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(headers.len()) {
            if i > 0 {
                out.push('\t');
            }
            out.push_str(&sanitize_tsv_cell(cell));
        }
        out.push('\n');
    }
    out
}

pub(super) fn sanitize_tsv_cell(cell: &str) -> String {
    cell.replace(['\t', '\r', '\n'], " ")
}

const ENVELOPE_ARRAY_KEYS: &[&str] = &[
    "candidates",
    "items",
    "alerts",
    "rules",
    "positions",
    "documents",
    "rows",
    "catalysts",
];

fn project_json_fields(value: Value, fields: &[String]) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| project_object(item, fields))
                .collect(),
        ),
        Value::Object(map) => {
            // If any requested field matches a top-level key, project top-level keys directly.
            let has_top_level_match = fields.iter().any(|f| map.contains_key(f));
            if has_top_level_match {
                let mut out = Map::new();
                for f in fields {
                    if let Some(v) = map.get(f) {
                        out.insert(f.clone(), v.clone());
                    }
                }
                return Value::Object(out);
            }

            // Otherwise, if this is a standard list envelope (e.g. `discover`, `alerts check`),
            // project each item inside the matching array field (preserving empty arrays too).
            let mut empty_envelope_key: Option<&str> = None;
            for &key in ENVELOPE_ARRAY_KEYS {
                if let Some(Value::Array(items)) = map.get(key) {
                    if items.is_empty() {
                        empty_envelope_key.get_or_insert(key);
                        continue;
                    }
                    if items.iter().any(|it| {
                        it.as_object()
                            .is_some_and(|obj| fields.iter().any(|f| obj.contains_key(f)))
                    }) {
                        let projected_items: Vec<Value> = items
                            .iter()
                            .cloned()
                            .map(|it| project_object(it, fields))
                            .collect();
                        let mut out = Map::new();
                        out.insert(key.to_string(), Value::Array(projected_items));
                        return Value::Object(out);
                    }
                }
            }
            if let Some(key) = empty_envelope_key {
                let mut out = Map::new();
                out.insert(key.to_string(), Value::Array(Vec::new()));
                return Value::Object(out);
            }

            // Fall back to empty object when none of the requested keys exist.
            Value::Object(Map::new())
        }
        other => other,
    }
}

fn project_object(value: Value, fields: &[String]) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for f in fields {
                if let Some(v) = map.get(f) {
                    out.insert(f.clone(), v.clone());
                }
            }
            Value::Object(out)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn compact_json_is_single_line_and_fields_projects_objects_and_arrays() {
        let opts = OutputOptions::from_cli(true, Some("ticker,grade"));
        let mut buf = Vec::new();
        opts.write_json(
            &mut buf,
            &json!([
                {"ticker": "VKTX", "grade": "A", "extra": 123},
                {"ticker": "ALMS", "grade": "B", "extra": 456}
            ]),
        )
        .unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert_eq!(text.lines().count(), 1);
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            parsed,
            json!([
                {"ticker": "VKTX", "grade": "A"},
                {"ticker": "ALMS", "grade": "B"}
            ])
        );
    }

    #[test]
    fn fields_projects_envelope_array_items() {
        let opts = OutputOptions::from_cli(true, Some("ticker,headline"));
        let mut buf = Vec::new();
        opts.write_json(
            &mut buf,
            &json!({
                "as_of": "2026-12-23",
                "candidates": [
                    {"ticker": "VKTX", "signal_score": 88, "headline": "Phase 3 readout"}
                ]
            }),
        )
        .unwrap();
        let parsed: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(
            parsed,
            json!({"candidates": [{"ticker": "VKTX", "headline": "Phase 3 readout"}]})
        );

        let mut empty_buf = Vec::new();
        opts.write_json(
            &mut empty_buf,
            &json!({"as_of": "2026-12-23", "candidates": []}),
        )
        .unwrap();
        let empty_parsed: Value = serde_json::from_slice(&empty_buf).unwrap();
        assert_eq!(empty_parsed, json!({"candidates": []}));
    }

    #[test]
    fn tsv_sanitizes_tabs_and_newlines() {
        let tsv = render_tsv(
            &["TICKER", "NOTE"],
            &[vec!["VKTX".into(), "line1\nline2\tok".into()]],
        );
        assert_eq!(tsv, "TICKER\tNOTE\nVKTX\tline1 line2 ok\n");
    }
}
