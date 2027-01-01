//! A report to send to someone who has neither the dump nor the tool: the
//! results of registry queries in one HTML file that loads nothing.
//! See docs/parity/specs/P3-08-html-report.md.

use std::fmt::Write as _;
use std::str::FromStr;

use serde::Serialize;

use super::registry::{run_query, Arrange, QueryTable, Row};
use super::CellValue;
use crate::graph::DominatorTree;
use crate::operation::stop_asked;
use crate::report::escape_html;
use crate::snapshot::Snapshot;

/// The most rows of one table's top level.
const TOP_ROWS: usize = 100;
/// The most rows of one level under a row of a tree.
const LEVEL_ROWS: usize = 25;
/// The levels of a tree shown under its top rows.
const LEVELS: usize = 6;
/// The most rows of one table, its levels counted.
const TABLE_ROWS: usize = 2000;

const NO_DETAILS: &str = "not built yet";

/// Which report to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    /// The overview, then the leak suspects.
    Suspects,
    Overview,
    TopComponents,
}

impl ReportKind {
    pub const NAMES: [&'static str; 3] = ["suspects", "overview", "top_components"];

    fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    fn title(self) -> &'static str {
        match self {
            Self::Suspects => "Leak suspects",
            Self::Overview => "Heap overview",
            Self::TopComponents => "Top components",
        }
    }
}

impl FromStr for ReportKind {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        [Self::Suspects, Self::Overview, Self::TopComponents]
            .into_iter()
            .find(|kind| kind.name() == name)
            .ok_or_else(|| format!("no report '{name}'; there are: {}", Self::NAMES.join(", ")))
    }
}

/// A report: what one HTML file holds, also written as JSON.
#[derive(Debug, Serialize)]
pub struct Report {
    pub report: &'static str,
    #[serde(skip)]
    title: &'static str,
    /// The dump's file name, without the folders it is in.
    pub heap: String,
    /// Which heap of the file this is, if the file holds several.
    pub heap_note: Option<String>,
    pub sections: Vec<Section>,
}

/// The answer of one query, or why there is none.
#[derive(Debug, Default, Serialize)]
pub struct Section {
    pub title: String,
    /// The query and its arguments, as `mnemosyne run` takes them.
    pub query: Vec<String>,
    pub columns: Vec<&'static str>,
    pub rows: Vec<Line>,
    /// Top rows left out.
    pub rows_cut: usize,
    pub not_available: Option<String>,
    /// The one row is shown as a list of names and values.
    #[serde(skip)]
    facts: bool,
}

/// One line of a section's table.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Line {
    Row {
        depth: usize,
        cells: Vec<CellValue>,
    },
    /// What was left out at this place.
    Cut {
        depth: usize,
        cut: String,
    },
}

/// Make report `kind` of one heap. `heap` is the file name shown in it.
pub fn html_report(
    kind: ReportKind,
    heap: &str,
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
) -> Report {
    let make = Maker {
        snapshot,
        dominator,
    };
    let sections = match kind {
        ReportKind::Overview => make.overview(),
        ReportKind::Suspects => {
            let mut sections = make.overview();
            sections.push(make.query("Leak suspects", &["find_leaks"]));
            sections.push(missing(
                "Reference paths and keywords of the suspects",
                NO_DETAILS,
            ));
            sections
        }
        ReportKind::TopComponents => make.components(),
    };
    Report {
        report: kind.name(),
        title: kind.title(),
        heap: heap.to_string(),
        heap_note: snapshot.heap_note(),
        sections,
    }
}

fn missing(title: &str, why: &str) -> Section {
    Section {
        title: title.to_string(),
        not_available: Some(why.to_string()),
        ..Section::default()
    }
}

struct Maker<'a, S> {
    snapshot: &'a S,
    dominator: &'a DominatorTree,
}

impl<S: Snapshot> Maker<'_, S> {
    fn overview(&self) -> Vec<Section> {
        let mut summary = self.query("Heap summary", &["heap_dump_overview"]);
        summary.facts = true;
        vec![
            summary,
            self.query("System properties", &["system_properties"]),
            self.threads(),
            self.query("Biggest objects", &["top_consumers"]),
            self.query("Biggest classes", &["top_consumers", "-by_class"]),
            self.query(
                "Biggest class loaders",
                &["top_consumers", "-by_class_loader"],
            ),
            self.query("Biggest packages", &["top_consumers", "-by_package"]),
            self.sorted("Class histogram", &["histogram"], Some("shallow_size")),
        ]
    }

    /// The threads with their stacks and what each frame holds. What the
    /// locals reference is left out, so that every thread has its place.
    fn threads(&self) -> Section {
        // Threads, frames, locals.
        const STACK_LEVELS: usize = 2;
        let command = ["thread_overview"];
        let mut section = self.made("Threads", &command, None, STACK_LEVELS);
        if section.not_available.is_none() && !section.rows.is_empty() {
            section.rows.push(Line::Cut {
                depth: 0,
                cut: "what the locals reference is not shown".to_string(),
            });
        }
        section
    }

    /// One section for each component, so that each can be closed.
    fn components(&self) -> Vec<Section> {
        const TITLE: &str = "Top components";
        let command = vec!["component_report_top".to_string()];
        let table = match run_query(&command, self.snapshot, self.dominator) {
            Ok(table) => table,
            Err(why) => return vec![missing(TITLE, &why)],
        };
        if table.is_empty() {
            let mut none = self.section(TITLE, command);
            none.columns = table.columns.iter().map(|column| column.name).collect();
            return vec![none];
        }
        let mut sections: Vec<Section> = (0..table.len().min(TOP_ROWS))
            .map(|at| {
                let row = table.row(at, self.snapshot, self.dominator);
                let name = match row.cells.first() {
                    Some(CellValue::Str(name)) => name.clone(),
                    _ => TITLE.to_string(),
                };
                let mut section = self.section(&name, command.clone());
                section.columns = table.columns.iter().map(|column| column.name).collect();
                self.add(&table, &row, 0, LEVELS, &mut section.rows);
                section
            })
            .collect();
        let cut = table.len() - sections.len();
        if let Some(last) = sections.last_mut() {
            last.rows_cut = cut;
        }
        sections
    }

    fn section(&self, title: &str, query: Vec<String>) -> Section {
        Section {
            title: title.to_string(),
            query,
            ..Section::default()
        }
    }

    fn query(&self, title: &str, command: &[&str]) -> Section {
        self.sorted(title, command, None)
    }

    fn sorted(&self, title: &str, command: &[&str], sort: Option<&str>) -> Section {
        self.made(title, command, sort, LEVELS)
    }

    /// A query's rows, with at most `levels` levels under its top rows.
    fn made(&self, title: &str, command: &[&str], sort: Option<&str>, levels: usize) -> Section {
        let command: Vec<String> = command.iter().map(|word| word.to_string()).collect();
        let arrange = Arrange {
            sort: sort.map(str::to_string),
            filters: Vec::new(),
        };
        let table = run_query(&command, self.snapshot, self.dominator).and_then(|mut table| {
            table.arrange(&arrange, self.snapshot, self.dominator)?;
            Ok(table)
        });
        let table = match table {
            Ok(table) => table,
            Err(why) => return missing(title, &why),
        };
        let mut section = self.section(title, command);
        section.columns = table.columns.iter().map(|column| column.name).collect();
        let shown = table.len().min(TOP_ROWS);
        let mut whole = 0;
        while whole < shown && section.rows.len() < TABLE_ROWS && !stop_asked() {
            let row = table.row(whole, self.snapshot, self.dominator);
            self.add(&table, &row, 0, levels, &mut section.rows);
            whole += 1;
        }
        section.rows_cut = table.len() - whole;
        section
    }

    /// `row`, and in a tree the rows under it as far as the limits allow. At
    /// depth `levels` the rows stop; a level below [`LEVELS`] says so itself.
    fn add(
        &self,
        table: &QueryTable,
        row: &Row,
        depth: usize,
        levels: usize,
        lines: &mut Vec<Line>,
    ) {
        lines.push(Line::Row {
            depth,
            cells: row.cells.clone(),
        });
        let done = depth == levels && levels < LEVELS;
        if done || !table.tree || !table.has_children(self.snapshot, self.dominator, row) {
            return;
        }
        let cut = |cut: String| Line::Cut {
            depth: depth + 1,
            cut,
        };
        if depth == levels || lines.len() >= TABLE_ROWS {
            lines.push(cut("the rows under this are not shown".to_string()));
            return;
        }
        let below = match table.below(row, self.snapshot, self.dominator) {
            Ok(below) => below,
            Err(why) => {
                lines.push(cut(format!("the rows under this are not available: {why}")));
                return;
            }
        };
        let mut shown = 0;
        while shown < below.len().min(LEVEL_ROWS) && lines.len() < TABLE_ROWS && !stop_asked() {
            let row = below.row(shown, self.snapshot, self.dominator);
            self.add(&below, &row, depth + 1, levels, lines);
            shown += 1;
        }
        if shown < below.len() {
            lines.push(cut(format!("{} more rows not shown", below.len() - shown)));
        }
    }
}

/// A cell as `mnemosyne run` writes it, an unset one being empty.
fn shown(cell: &CellValue) -> String {
    match cell {
        CellValue::Id(id) => format!("0x{id:08X}"),
        CellValue::Str(value) => value.clone(),
        CellValue::Int(value) => value.to_string(),
        CellValue::Bool(value) => value.to_string(),
        CellValue::Null => String::new(),
        CellValue::Share(part, whole) => {
            format!("{:.2}%", *part as f64 * 100.0 / (*whole).max(1) as f64)
        }
    }
}

/// A column's name as a person reads it.
fn heading(column: &str) -> String {
    column.replace('_', " ")
}

/// `text` from the dump, made safe to put in the page.
fn safe(text: &str) -> String {
    if text.chars().any(char::is_control) {
        let visible: String = text
            .chars()
            .map(|c| if c.is_control() { '\u{fffd}' } else { c })
            .collect();
        escape_html(&visible)
    } else {
        escape_html(text)
    }
}

const STYLE: &str =
    "body{font:14px/1.4 system-ui,sans-serif;margin:24px;color:#1a1a1a;background:#fff}\
summary h2{display:inline;font-size:18px}\
details{margin:16px 0}\
table{border-collapse:collapse;margin-top:8px}\
th,td{border:1px solid #ccc;padding:3px 8px;text-align:left;vertical-align:top;\
white-space:pre-wrap;overflow-wrap:anywhere}\
th{background:#f2f2f2}\
td.n{text-align:right;white-space:nowrap}\
.note{color:#666;font-style:italic}\
@media(prefers-color-scheme:dark){body{color:#ddd;background:#1b1b1b}th{background:#2a2a2a}\
th,td{border-color:#444}.note{color:#999}}";

impl Report {
    /// The whole report as one page that runs no script and loads nothing.
    pub fn to_html(&self) -> String {
        let mut page = String::new();
        let title = format!("{}: {}", self.title, safe(&self.heap));
        // Writing to a string cannot fail.
        let _ = write!(
            page,
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta http-equiv=\"Content-Security-Policy\" \
             content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
             <title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n\
             <h1>{title}</h1>\n"
        );
        if let Some(note) = &self.heap_note {
            let _ = writeln!(page, "<p class=\"note\">{}</p>", safe(note));
        }
        page.push_str("<nav>\n<ol>\n");
        for (at, section) in self.sections.iter().enumerate() {
            let _ = writeln!(
                page,
                "<li><a href=\"#s{at}\">{}</a></li>",
                safe(&section.title)
            );
        }
        page.push_str("</ol>\n</nav>\n");
        for (at, section) in self.sections.iter().enumerate() {
            let _ = writeln!(
                page,
                "<details open id=\"s{at}\">\n<summary><h2>{}</h2></summary>",
                safe(&section.title)
            );
            section.write(&mut page);
            page.push_str("</details>\n");
        }
        page.push_str("</body>\n</html>\n");
        page
    }
}

impl Section {
    fn write(&self, page: &mut String) {
        let note = |page: &mut String, text: &str| {
            let _ = writeln!(page, "<p class=\"note\">{}</p>", safe(text));
        };
        if let Some(why) = &self.not_available {
            note(page, &format!("not available: {why}"));
            return;
        }
        if self.facts {
            page.push_str("<table>\n");
            if let Some(Line::Row { cells, .. }) = self.rows.first() {
                for (name, cell) in self.columns.iter().zip(cells) {
                    if *cell != CellValue::Null {
                        let _ = writeln!(
                            page,
                            "<tr><th>{}</th><td>{}</td></tr>",
                            heading(name),
                            safe(&shown(cell))
                        );
                    }
                }
            }
            page.push_str("</table>\n");
            return;
        }
        if self.rows.is_empty() {
            note(page, "No rows.");
            return;
        }
        page.push_str("<table>\n<tr>");
        for name in &self.columns {
            let _ = write!(page, "<th>{}</th>", heading(name));
        }
        page.push_str("</tr>\n");
        for line in &self.rows {
            match line {
                Line::Row { depth, cells } => {
                    page.push_str("<tr>");
                    for (at, cell) in cells.iter().enumerate() {
                        let number = matches!(cell, CellValue::Int(_) | CellValue::Share(..));
                        let class = if number { " class=\"n\"" } else { "" };
                        let indent = if at == 0 && *depth > 0 {
                            format!(" style=\"padding-left:{}px\"", 8 + depth * 20)
                        } else {
                            String::new()
                        };
                        let _ = write!(page, "<td{class}{indent}>{}</td>", safe(&shown(cell)));
                    }
                    page.push_str("</tr>\n");
                }
                Line::Cut { depth, cut } => {
                    let _ = writeln!(
                        page,
                        "<tr><td class=\"note\" colspan=\"{}\" style=\"padding-left:{}px\">{}</td></tr>",
                        self.columns.len(),
                        8 + depth * 20,
                        safe(cut)
                    );
                }
            }
        }
        page.push_str("</table>\n");
        if self.rows_cut > 0 {
            note(page, &format!("{} more rows not shown.", self.rows_cut));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{parse_hprof, test_fixtures::build_leak_fixture};

    const NASTY: &str = "<script>alert('a&b')</script>";

    fn report(kind: ReportKind, heap: &str, class: &str) -> Report {
        let graph = parse_hprof(&build_leak_fixture(&[class])).unwrap();
        let dominator = build_dominator_tree(&graph);
        html_report(kind, heap, &graph, &dominator)
    }

    #[test]
    fn strings_of_the_dump_are_shown_as_text() {
        for kind in ReportKind::NAMES {
            let page = report(kind.parse().unwrap(), NASTY, NASTY).to_html();
            assert!(!page.contains("<script"), "{kind}");
            assert!(page.contains("&lt;script&gt;alert(&#x27;a&amp;b&#x27;)"));
        }
    }

    #[test]
    fn the_page_loads_nothing() {
        let page = report(ReportKind::Suspects, "a.hprof", "com/example/Leak").to_html();
        for loads in ["src=", "<link", "url(", "@import", "http://", "https://"] {
            assert!(!page.contains(loads), "{loads}");
        }
    }

    #[test]
    fn what_cannot_be_answered_says_so() {
        let made = report(ReportKind::Overview, "a.hprof", "com/example/Leak");
        // This dump holds no java.lang.System.
        let properties = made
            .sections
            .iter()
            .find(|s| s.title == "System properties")
            .unwrap();
        let why = properties.not_available.as_deref().unwrap();
        assert!(why.contains("not available"), "{why}");
        assert!(made
            .to_html()
            .contains(&format!("not available: {}", safe(why))));
    }

    #[test]
    fn an_unknown_report_is_refused() {
        let error = "summary".parse::<ReportKind>().unwrap_err();
        assert!(error.contains("suspects, overview, top_components"));
    }
}
