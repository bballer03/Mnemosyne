use super::binary_parser::ParserProgress;
use super::gzip::DumpReader;
use super::tags::tag_name;
use crate::errors::{CoreError, CoreResult};
use crate::operation::NoopOperationObserver;
use byteorder::{BigEndian, ReadBytesExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeapSummary {
    pub heap_path: String,
    /// Reachable objects, classes included. `None` until an object graph has
    /// been built: the record scan alone cannot count them.
    pub total_objects: Option<u64>,
    /// Used heap: the shallow sizes of the reachable objects, as MAT reports
    /// it. `None` until an object graph has been built.
    pub total_size_bytes: Option<u64>,
    /// Size of the dump file. `None` when the source was a snapshot.
    #[serde(default)]
    pub file_size_bytes: Option<u64>,
    pub classes: Vec<ClassStat>,
    pub generated_at: SystemTime,
    pub header: Option<HprofHeader>,
    pub total_records: u64,
    pub record_stats: Vec<RecordStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClassStat {
    pub name: String,
    pub instances: u64,
    pub total_size_bytes: u64,
    pub percentage: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeapDiff {
    pub before: String,
    pub after: String,
    /// Change in used heap. `None` unless both dumps gave an object graph.
    pub delta_bytes: Option<i64>,
    /// `None` unless both dumps gave an object graph.
    pub delta_objects: Option<i64>,
    /// The classes whose shallow size changed most. `None` unless both dumps
    /// gave an object graph.
    pub changed_classes: Option<Vec<ClassDelta>>,
    /// How many classes changed their shallow size; the list holds only the
    /// biggest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_class_total: Option<u64>,
    /// How many classes `class_diff` was cut from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_diff_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_diff: Option<Vec<ClassLevelDelta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_diff: Option<crate::diff::ObjectDiffReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassDelta {
    pub name: String,
    pub before_bytes: u64,
    pub after_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassLevelDelta {
    pub class_name: String,
    pub before_instances: u64,
    pub after_instances: u64,
    pub before_shallow_bytes: u64,
    pub after_shallow_bytes: u64,
    pub before_retained_bytes: u64,
    pub after_retained_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeapParseJob {
    pub path: String,
    pub include_strings: bool,
    pub max_objects: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HprofHeader {
    pub format: String,
    pub identifier_size: u32,
    pub timestamp_millis: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecordStat {
    pub tag: u8,
    pub name: String,
    pub count: u64,
    pub bytes: u64,
}

impl HeapSummary {
    /// The used heap in bytes, for prompts and structured text.
    pub fn used_heap_bytes_label(&self) -> String {
        self.total_size_bytes
            .map_or_else(|| "not available".into(), |n| n.to_string())
    }

    /// The used heap as text for reports.
    pub fn used_heap_label(&self) -> String {
        self.total_size_bytes.map_or_else(
            || "not available".into(),
            crate::report::renderer::format_byte_count,
        )
    }

    /// The object count as text for reports.
    pub fn object_count_label(&self) -> String {
        self.total_objects
            .map_or_else(|| "not available".into(), |n| n.to_string())
    }
}

pub fn parse_heap(job: &HeapParseJob) -> CoreResult<HeapSummary> {
    let mut reader = DumpReader::open(Path::new(&job.path))?;
    let header = parse_hprof_header(&mut reader)?;
    let total_bytes = reader.file_length;
    let mut progress = ParserProgress::new(
        &NoopOperationObserver,
        total_bytes,
        reader.packed_read.clone(),
    );
    progress.report(0, true);
    let read = header.format.len() as u64 + 1 + 4 + 8;
    let (total_records, record_stats) = scan_hprof_records(&mut reader, read, &mut progress)?;
    progress.report(total_bytes, true);
    // Record sizes are of the unpacked dump.
    let classes = summarize_class_stats(&record_stats, reader.unpacked);

    Ok(HeapSummary {
        heap_path: job.path.clone(),
        total_objects: None,
        total_size_bytes: None,
        file_size_bytes: Some(reader.file_length),
        classes,
        generated_at: SystemTime::now(),
        header: Some(header),
        total_records,
        record_stats,
    })
}

pub(super) fn parse_hprof_header<R: Read>(reader: &mut R) -> CoreResult<HprofHeader> {
    let mut header_bytes = Vec::with_capacity(64);
    loop {
        let mut byte = [0u8; 1];
        if reader.read(&mut byte)? == 0 {
            return Err(CoreError::HprofParseError {
                phase: "header".into(),
                detail: "unexpected EOF while reading header".into(),
            });
        }
        if byte[0] == 0 {
            break;
        }
        if header_bytes.len() > 1024 {
            return Err(CoreError::HprofParseError {
                phase: "header".into(),
                detail: "header string exceeded 1024 bytes — this may not be an HPROF file".into(),
            });
        }
        header_bytes.push(byte[0]);
    }

    let format = String::from_utf8(header_bytes).map_err(|err| CoreError::HprofParseError {
        phase: "header".into(),
        detail: format!("invalid header string: {err}"),
    })?;
    let identifier_size = reader.read_u32::<BigEndian>()?;
    let timestamp_millis = reader.read_u64::<BigEndian>()?;

    Ok(HprofHeader {
        format,
        identifier_size,
        timestamp_millis,
    })
}

fn scan_hprof_records<R: Read>(
    reader: &mut R,
    mut read: u64,
    progress: &mut ParserProgress<'_>,
) -> CoreResult<(u64, Vec<RecordStat>)> {
    use std::io::ErrorKind;

    let mut total_records = 0u64;
    let mut stats: HashMap<u8, RecordStat> = HashMap::new();

    loop {
        let tag = match reader.read_u8() {
            Ok(tag) => tag,
            Err(err) if err.kind() == ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(err.into()),
        };

        let _time_delta = reader.read_u32::<BigEndian>()?;
        let length = reader.read_u32::<BigEndian>()?;

        skip_bytes(reader, length as u64)?;

        let entry = stats.entry(tag).or_insert_with(|| RecordStat {
            tag,
            name: tag_name(tag).into(),
            count: 0,
            bytes: 0,
        });
        entry.count += 1;
        entry.bytes += length as u64;
        total_records += 1;
        read += 9 + u64::from(length);
        progress.report(read, false);
    }

    let mut record_stats: Vec<RecordStat> = stats.into_values().collect();
    record_stats.sort_by_key(|b| std::cmp::Reverse(b.bytes));

    Ok((total_records, record_stats))
}

pub(super) fn skip_bytes<R: Read>(reader: &mut R, len: u64) -> CoreResult<()> {
    let mut remaining = len;
    let mut buffer = [0u8; 8 * 1024];
    while remaining > 0 {
        let to_read = buffer.len().min(remaining as usize);
        reader.read_exact(&mut buffer[..to_read])?;
        remaining -= to_read as u64;
    }
    Ok(())
}

fn object_record_category_name(tag: u8) -> Option<&'static str> {
    match tag {
        0x21 => Some("INSTANCE_DUMP"),
        0x22 => Some("OBJECT_ARRAY_DUMP"),
        0x23 => Some("PRIMITIVE_ARRAY_DUMP"),
        _ => None,
    }
}

fn summarize_class_stats(record_stats: &[RecordStat], total_size_bytes: u64) -> Vec<ClassStat> {
    if total_size_bytes == 0 {
        return Vec::new();
    }

    let total_bytes = total_size_bytes as f64;
    record_stats
        .iter()
        .filter(|stat| matches!(stat.tag, 0x21..=0x23))
        .filter_map(|stat| {
            let name = object_record_category_name(stat.tag)?;
            let percentage = if stat.bytes == 0 {
                0.0
            } else {
                ((stat.bytes as f64 / total_bytes) * 100.0) as f32
            };
            Some(ClassStat {
                name: name.into(),
                instances: stat.count,
                total_size_bytes: stat.bytes,
                percentage,
            })
        })
        .collect()
}

impl HeapSummary {
    pub fn placeholder(path: &str) -> Self {
        Self {
            heap_path: path.into(),
            total_objects: Some(1_234_567),
            total_size_bytes: Some(2_453_291_008),
            file_size_bytes: None,
            classes: vec![ClassStat {
                name: "java.lang.String".into(),
                instances: 421_032,
                total_size_bytes: 441_651_200,
                percentage: 18.0,
            }],
            generated_at: SystemTime::now(),
            header: None,
            total_records: 0,
            record_stats: Vec::new(),
        }
    }
}

impl HeapDiff {
    pub fn placeholder(before: &str, after: &str) -> Self {
        Self {
            before: before.into(),
            after: after.into(),
            delta_bytes: Some(-347_000_000),
            delta_objects: Some(-250_000),
            changed_classes: Some(vec![ClassDelta {
                name: "com.example.UserSession".into(),
                before_bytes: 385_000_000,
                after_bytes: 89_000_000,
            }]),
            class_diff: None,
            changed_class_total: Some(1),
            class_diff_total: None,
            object_diff: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::tags::{
        TAG_CONTROL_SETTINGS, TAG_CPU_SAMPLES, TAG_HEAP_DUMP_END, TAG_HEAP_DUMP_SEGMENT,
    };

    #[test]
    fn summarizes_class_stats_from_records() {
        let record_stats = vec![
            RecordStat {
                tag: 0x21,
                name: "INSTANCE_DUMP".into(),
                count: 10,
                bytes: 512,
            },
            RecordStat {
                tag: 0x07,
                name: "HEAP_SUMMARY".into(),
                count: 1,
                bytes: 128,
            },
            RecordStat {
                tag: 0x22,
                name: "OBJECT_ARRAY_DUMP".into(),
                count: 4,
                bytes: 256,
            },
        ];

        let classes = summarize_class_stats(&record_stats, 1024);
        assert_eq!(2, classes.len());
        assert_eq!("INSTANCE_DUMP", classes[0].name);
        assert_eq!(10, classes[0].instances);
        assert!(classes[0].percentage > 45.0 && classes[0].percentage < 55.0);
        assert_eq!("OBJECT_ARRAY_DUMP", classes[1].name);
    }

    #[test]
    fn handles_zero_length_heaps() {
        let classes = summarize_class_stats(&[], 0);
        assert!(classes.is_empty());
    }

    #[test]
    fn tag_names_follow_hprof_top_level_spec() {
        assert_eq!(tag_name(TAG_CPU_SAMPLES), "CPU_SAMPLES");
        assert_eq!(tag_name(TAG_CONTROL_SETTINGS), "CONTROL_SETTINGS");
        assert_eq!(tag_name(TAG_HEAP_DUMP_SEGMENT), "HEAP_DUMP_SEGMENT");
        assert_eq!(tag_name(TAG_HEAP_DUMP_END), "HEAP_DUMP_END");
        assert_eq!(tag_name(0x21), "UNKNOWN");
        assert_eq!(tag_name(0x24), "UNKNOWN");
    }

    #[test]
    fn object_record_category_names_stay_human_readable() {
        assert_eq!(object_record_category_name(0x21), Some("INSTANCE_DUMP"));
        assert_eq!(object_record_category_name(0x22), Some("OBJECT_ARRAY_DUMP"));
        assert_eq!(
            object_record_category_name(0x23),
            Some("PRIMITIVE_ARRAY_DUMP")
        );
        assert_eq!(object_record_category_name(0x1C), None);
    }
}
