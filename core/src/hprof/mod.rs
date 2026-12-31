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

/// The text of an HPROF name record. The JVM writes names as modified UTF-8: a
/// letter outside the basic plane is two surrogates of three bytes each, and NUL
/// is `C0 80`. A lone surrogate is no letter, so it becomes one U+FFFD.
pub(crate) fn decode_name(bytes: Vec<u8>) -> String {
    let bytes = match String::from_utf8(bytes) {
        Ok(name) => return name,
        Err(error) => error.into_bytes(),
    };
    let mut utf8 = Vec::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    loop {
        // Neither ED nor C0 occurs inside another character.
        rest = match rest {
            [] => break,
            [0xC0, 0x80, tail @ ..] => {
                utf8.push(0);
                tail
            }
            [0xED, a @ 0xA0..=0xAF, b @ 0x80..=0xBF, 0xED, c @ 0xB0..=0xBF, d @ 0x80..=0xBF, tail @ ..] =>
            {
                let bits = |byte: &u8| u32::from(byte & 0x3F);
                let high = (bits(a) & 0x0F) << 6 | bits(b);
                let low = (bits(c) & 0x0F) << 6 | bits(d);
                let letter = char::from_u32(0x10000 + (high << 10 | low))
                    .expect("a surrogate pair is a character");
                utf8.extend(letter.encode_utf8(&mut [0; 4]).bytes());
                tail
            }
            [0xED, 0xA0..=0xBF, 0x80..=0xBF, tail @ ..] => {
                utf8.extend("\u{FFFD}".bytes());
                tail
            }
            [byte, tail @ ..] => {
                utf8.push(*byte);
                tail
            }
        };
    }
    String::from_utf8_lossy(&utf8).into_owned()
}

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
mod name_tests {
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

    #[test]
    fn decodes_names_as_modified_utf8() {
        for (bytes, name) in [
            (&b"Gr\xC3\xB6\xC3\x9Fe"[..], "Größe"),
            // U+1D518, U+10000 and U+10FFFF as surrogate pairs.
            (b"a\xED\xA0\xB5\xED\xB4\x98b", "a\u{1D518}b"),
            (b"\xED\xA0\x80\xED\xB0\x80", "\u{10000}"),
            (b"\xED\xAF\xBF\xED\xBF\xBF", "\u{10FFFF}"),
            // Some writers use plain UTF-8.
            (b"\xF0\x9D\x94\x98", "\u{1D518}"),
            (b"a\xC0\x80b", "a\0b"),
            // Lone and swapped surrogates, then a pair.
            (b"\xED\xA0\xB5x", "\u{FFFD}x"),
            (b"\xED\xB4\x98\xED\xA0\xB5", "\u{FFFD}\u{FFFD}"),
            (b"\xED\xA0\xB5\xED\xA0\xB5\xED\xB4\x98", "\u{FFFD}\u{1D518}"),
            // U+D7FF is the last letter before the surrogates.
            (b"\xED\x9F\xBF\xED\xA0", "\u{D7FF}\u{FFFD}\u{FFFD}"),
            (b"a\xFFb", "a\u{FFFD}b"),
        ] {
            assert_eq!(super::decode_name(bytes.to_vec()), name, "{bytes:x?}");
        }
    }
}
