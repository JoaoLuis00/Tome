use rust_decimal::{Decimal, dec};

use crate::ids::TransactionId;

#[derive(Clone, Copy)]
pub(super) enum Align {
    Left,
    Right,
}

pub(super) fn render_table(headers: &[&str], alignments: &[Align], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(headers.len()) {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }

    let mut out = String::new();
    format_row(&mut out, headers, alignments, &widths);
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        out.push_str(&"-".repeat(*w));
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
        let pad = " ".repeat(widths[i].saturating_sub(cell.chars().count()));
        match alignments[i] {
            Align::Left => {
                out.push_str(cell);
                out.push_str(&pad);
            }
            Align::Right => {
                out.push_str(&pad);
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
    let r = value.round_dp(2);
    format!("{}{:.2}", if r > Decimal::ZERO { "+" } else { "" }, r)
}

pub(super) fn format_qty(value: Decimal) -> String {
    value.normalize().to_string()
}

pub(super) fn format_pct(numerator: Decimal, denominator: Decimal) -> String {
    if denominator.is_zero() {
        return "-".to_string();
    }
    let pct = ((numerator / denominator) * Decimal::ONE_HUNDRED).round_dp(2);
    format!("{}{:.2}%", if pct > Decimal::ZERO { "+" } else { "" }, pct)
}

pub(super) fn format_countdown(days: i64) -> String {
    match days.cmp(&0) {
        std::cmp::Ordering::Equal => "today".to_string(),
        std::cmp::Ordering::Greater => format!("+{days}d"),
        std::cmp::Ordering::Less => format!("{days}d"),
    }
}

pub(super) fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(super) fn truncate_trimmed(s: &str, max_chars: usize) -> String {
    truncate_ellipsis(s.trim(), max_chars)
}

pub(super) fn format_compact(v: Decimal) -> String {
    format_compact_prefixed(v, "")
}

pub(super) fn opt_or<T>(val: Option<T>, fallback: &str, f: impl FnOnce(T) -> String) -> String {
    val.map_or_else(|| fallback.to_string(), f)
}

pub(super) fn format_compact_prefixed(v: Decimal, prefix: &str) -> String {
    let abs = v.abs();
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if abs >= dec!(1_000_000_000) {
        format!(
            "{sign}{prefix}{:.2}B",
            (abs / dec!(1_000_000_000)).round_dp(2)
        )
    } else if abs >= dec!(1_000_000) {
        format!("{sign}{prefix}{:.1}M", (abs / dec!(1_000_000)).round_dp(1))
    } else if abs >= dec!(1_000) {
        format!("{sign}{prefix}{:.1}K", (abs / dec!(1_000)).round_dp(1))
    } else {
        format!("{sign}{prefix}{abs}")
    }
}

/// Uses the trailing random hex characters of the UUIDv7 (not the leading
/// timestamp bits) so transactions recorded in the same second stay distinct.
pub(super) fn short_id(id: TransactionId) -> String {
    let full = id.to_string();
    full[full.len().saturating_sub(8)..].to_string()
}
