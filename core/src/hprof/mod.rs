pub mod binary_parser;
mod gzip;
pub mod heaps;
pub mod object_graph;
mod object_table;
pub(crate) mod values;
pub use values::DUMP_UNAVAILABLE;
pub mod overview;
pub mod parser;
pub mod tags;

#[cfg(any(test, feature = "test-fixtures"))]
pub mod test_fixtures;

pub use binary_parser::*;
pub(crate) use heaps::remember as remember_heaps;
pub use heaps::{last_heap_note, select_heap, Heaps};
pub use object_graph::*;
pub use object_table::Object;
pub(crate) use object_table::ObjectTable;
pub use overview::{
    parse_hprof_overview, parse_hprof_overview_file, GcRootKind, OverviewClassStat,
    OverviewClassStats, OverviewInstanceStat, OverviewOptions, OverviewSummary,
    OverviewThreadFrame, DEFAULT_MAX_CLASS_TABLE_SIZE, DEFAULT_MAX_THREAD_FRAMES,
    DEFAULT_TOP_N_CLASSES, DEFAULT_TOP_N_INSTANCES,
};
pub use parser::*;
pub use tags::*;

#[cfg(any(test, feature = "test-fixtures"))]
pub use test_fixtures::*;

/// The Java source form of an HPROF class name: `[Ljava/lang/Object;` is
/// `java.lang.Object[]`. Parsers apply it once, so no reader has to.
pub(crate) fn java_class_name(raw: &str) -> String {
    let element = raw.trim_start_matches('[');
    let depth = raw.len() - element.len();
    let element = match element {
        _ if depth == 0 => element,
        "Z" => "boolean",
        "B" => "byte",
        "C" => "char",
        "S" => "short",
        "I" => "int",
        "J" => "long",
        "F" => "float",
        "D" => "double",
        _ => element
            .strip_prefix('L')
            .and_then(|name| name.strip_suffix(';'))
            .unwrap_or(element),
    };
    element.replace('/', ".") + &"[]".repeat(depth)
}

#[cfg(test)]
mod java_class_name_tests {
    #[test]
    fn converts_hprof_names() {
        for (raw, java) in [
            ("java/lang/String", "java.lang.String"),
            ("[Ljava/lang/Object;", "java.lang.Object[]"),
            ("[[B", "byte[][]"),
            ("com/example/Outer$Inner", "com.example.Outer$Inner"),
            ("byte[]", "byte[]"),
        ] {
            assert_eq!(super::java_class_name(raw), java);
        }
    }
}
