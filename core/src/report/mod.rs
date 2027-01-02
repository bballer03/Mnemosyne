pub mod diff;
pub mod flamegraph;
pub mod inspect;
pub mod renderer;

pub use flamegraph::*;
pub use renderer::*;

/// `bytes / unit` for a `_mb` or `_gb` field: two decimals, or more when those
/// would show a size that is not zero as `0.00`.
pub(crate) fn in_unit(bytes: u64, unit: u64) -> String {
    let value = bytes as f64 / unit as f64;
    let decimals = if bytes == 0 || value >= 0.005 {
        2
    } else {
        1 + (-value.log10().floor()) as usize
    };
    format!("{value:.decimals$}")
}

/// What to print beside a list that holds only the first `shown` of `total`.
pub fn cut_note(shown: usize, total: u64, noun: &str) -> Option<String> {
    (total > shown as u64).then(|| format!("Showing {shown} of {total} {noun}."))
}

/// Byte size for text output: `48 B`, `1.20 KB`, `1.20 MB`, `1.20 GB`.
/// A small size keeps its own unit, so it never prints as zero.
pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    let value = bytes as f64;
    if value >= GIB {
        format!("{:.2} GB", value / GIB)
    } else if value >= MIB {
        format!("{:.2} MB", value / MIB)
    } else if value >= KIB {
        format!("{:.2} KB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}
