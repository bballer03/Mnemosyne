pub mod diff;
pub mod flamegraph;
pub mod inspect;
pub mod renderer;

pub use flamegraph::*;
pub use renderer::*;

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
