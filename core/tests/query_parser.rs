use mnemosyne_core::query::{
    parse_query, parse_query_statement, ClassPattern, Expr, Pattern, QueryStatement, SelectKind,
    Source, MAX_MULTI_CLASS_FROM_LIST_SIZE,
};

fn classes(text: &str) -> Vec<ClassPattern> {
    match parse_query(text).expect("query should parse").from.source {
        Source::Classes(patterns) => patterns,
        other => panic!("{text}: {other:?}"),
    }
}

fn filter(condition: &str) -> Expr {
    parse_query(&format!("SELECT * FROM a.B s WHERE {condition}"))
        .expect("query should parse")
        .filter
        .expect("a WHERE clause")
}

fn refused(text: &str, why: &str) {
    let error = parse_query(text).expect_err(text).to_string();
    assert!(error.contains(why), "{text}: {error}");
    assert!(error.contains(" at byte "), "{text}: {error}");
}

#[test]
fn class_names_are_quoted_patterns_or_plain_names() {
    let exact = |name: &str| ClassPattern::Exact(name.into());
    let regex = |text: &str| ClassPattern::Regex(Pattern(regex::Regex::new(text).unwrap()));
    // In a quoted name `[]` is itself, and so is a `$` that is not at the end.
    assert_eq!(
        classes(r#"SELECT * FROM "java.util.HashMap$Node[]""#),
        [regex(r"^(?:java.util.HashMap\$Node\[\])$")]
    );
    assert_eq!(
        classes(r#"SELECT * FROM "a\$B|[cd]$""#),
        [regex(r"^(?:a\$B|[cd]$)$")]
    );
    assert_eq!(
        classes("SELECT * FROM java.util.HashMap$Node[][] n"),
        [exact("java.util.HashMap$Node[][]")]
    );
    // MAT refuses `*B`, which here stands for any name ending in B.
    assert_eq!(
        classes(r#"SELECT * FROM "a.*", "*B""#),
        [regex("^(?:a.*)$"), ClassPattern::Glob("*B".into())]
    );
    refused(r#"SELECT * FROM "(a""#, "invalid regex");
    refused(r#"SELECT * FROM "a.B","#, "expected identifier");
    refused(r#"SELECT * FROM """#, "expected a class name");
    let many = [r#""a.B""#; MAX_MULTI_CLASS_FROM_LIST_SIZE + 1].join(", ");
    refused(&format!("SELECT * FROM {many}"), "exceeds limit");
}

#[test]
fn a_column_is_headed_by_its_text_or_its_name() {
    let query = parse_query(
        r#"SELECT s, s.value.@length, toHex( s.@objectAddress ), this$0 AS "outer one", s.a[1:-1] AS part FROM a.B s"#,
    )
    .expect("query should parse");
    let SelectKind::Items(items) = query.select.kind else {
        panic!("a select list");
    };
    let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "s",
            "s.value.@length",
            "toHex( s.@objectAddress )",
            "outer one",
            "part"
        ]
    );
    assert_eq!(query.from.alias.as_deref(), Some("s"));
}

#[test]
fn or_binds_loosest_then_and_then_equality_then_order() {
    let grouped = |plain: &str, bracketed: &str| assert_eq!(filter(plain), filter(bracketed));
    grouped(
        "a = 1 or b = 2 and c = 3",
        "(a = 1) or ((b = 2) and (c = 3))",
    );
    grouped("a > 1 = false", "(a > 1) = false");
    grouped("a + 2 * 3 - 1 < 4", "((a + (2 * 3)) - 1) < 4");
    grouped("A = 1 AND b = 2", "A = 1 and b = 2");
}

#[test]
fn literals() {
    let value = |text: &str| match filter(&format!("x = {text}")) {
        Expr::Compare(_, _, value) => *value,
        other => panic!("{text}: {other:?}"),
    };
    assert_eq!(value("5"), Expr::Int(5));
    assert_eq!(value("5L"), Expr::Int(5));
    assert_eq!(value("1.5"), Expr::Float(1.5));
    assert_eq!(value("2e3"), Expr::Float(2000.0));
    assert_eq!(value("0x1F"), Expr::Address(31));
    assert_eq!(value("'a'"), Expr::Char('a'));
    assert_eq!(value("'ab'"), Expr::Str("ab".into()));
    assert_eq!(value(r#""a\\.b\.c\"d""#), Expr::Str(r#"a\.b\.c"d"#.into()));
    assert_eq!(value("TRUE"), Expr::Bool(true));
    assert_eq!(value("Null"), Expr::Null);
}

#[test]
fn sub_selects_and_unions() {
    let inner = |text: &str| match parse_query(text).expect("query should parse").from.source {
        Source::Query(inner) => inner,
        other => panic!("{text}: {other:?}"),
    };
    inner("SELECT * FROM OBJECTS (SELECT * FROM OBJECTS (SELECT * FROM a.B))");
    inner("SELECT * FROM (SELECT * FROM a.B) x");
    filter("s IN (SELECT OBJECTS s.a FROM a.B s) and s.b NOT IN (1, 2)");

    for text in [
        "SELECT * FROM a.B UNION SELECT * FROM a.C",
        "SELECT * FROM a.B UNION (SELECT * FROM a.C) UNION (SELECT * FROM a.D)",
    ] {
        let statement = parse_query_statement(text).expect("statement should parse");
        assert!(matches!(statement, QueryStatement::Union(_)), "{text}");
        refused(text, "expected end of query");
    }
}

#[test]
fn what_cannot_be_run_is_refused_by_name() {
    refused("SELECT FROM", "expected a value");
    refused("SELECT * FROM a.B WHERE", "expected identifier");
    refused("SELECT s.size() FROM a.B s", "method 'size()'");
    refused("SELECT sizeof(s) FROM a.B s", "function 'sizeof()'");
    refused("SELECT @nothing FROM a.B", "'@nothing'");
    refused("SELECT * FROM a.B WHERE a =~ \"(\"", "invalid regex");
    refused("SELECT * FROM a.B WHERE a LIKE 5", "quoted regex");
    refused("SELECT * FROM a.B WHERE a implements a.C", "instanceof");
    refused("SELECT a AS x FROM a.B WHERE a NOT 5", "after NOT");
    refused("SELECT AS RETAINED SET a FROM a.B", "takes * or OBJECTS");
    refused("SELECT * FROM a.B extra words", "expected end of query");
    // A deeply nested query is refused, not run until the stack ends.
    let deep = format!("SELECT * FROM a.B WHERE {}1", "(".repeat(10_000));
    refused(&deep, "nested too deeply");
    let deep = format!("SELECT * FROM a.B WHERE {}1", "-".repeat(10_000));
    refused(&deep, "nested too deeply");
}
