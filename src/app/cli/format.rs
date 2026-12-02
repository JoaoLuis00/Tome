use rust_decimal::Decimal;

use crate::ids::TransactionId;

#[derive(Clone, Copy)]
pub(super) enum Align {
    Left,
    Right,
}

pub(super) fn render_table(headers: &[&str], alignments: &[Align], rows: &[Vec<String>]) -> String {
    let cols = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(cols) {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }

    let mut out = String::new();
    format_row(&mut out, headers, alignments, &widths);

    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        for _ in 0..*w {
            out.push('-');
        }
    }
    out.push('\n');

    for row in rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        format_row(&mut out, &cells, alignments, &widths);
    }

    out
}

fn format_row(out: &mut String, cells: &[&str], alignments: &[Align], widths: &[usize]) {
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        let width = widths[i];
        let len = cell.chars().count();
        let pad = width.saturating_sub(len);
        match alignments[i] {
            Align::Left => {
                out.push_str(cell);
                for _ in 0..pad {
                    out.push(' ');
                }
            }
            Align::Right => {
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str(cell);
            }
        }
    }
    out.push('\n');
}

pub(super) fn format_money(value: Decimal) -> String {
    format!("{:.2}", value.round_dp(2))
}

pub(super) fn format_signed_money(value: Decimal) -> String {
    let rounded = value.round_dp(2);
    if rounded > Decimal::ZERO {
        format!("+{:.2}", rounded)
    } else {
        format!("{:.2}", rounded)
    }
}

pub(super) fn format_qty(value: Decimal) -> String {
    value.normalize().to_string()
}

pub(super) fn format_pct(numerator: Decimal, denominator: Decimal) -> String {
    if denominator.is_zero() {
        return "-".to_string();
    }
    let pct = ((numerator / denominator) * Decimal::ONE_HUNDRED).round_dp(2);
    if pct > Decimal::ZERO {
        format!("+{:.2}%", pct)
    } else {
        format!("{:.2}%", pct)
    }
}

/// Uses the trailing random hex characters of the UUIDv7 (not the leading
/// timestamp bits) so transactions recorded in the same second stay distinct.
pub(super) fn short_id(id: TransactionId) -> String {
    let full = id.to_string();
    full[full.len().saturating_sub(8)..].to_string()
}
