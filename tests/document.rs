//! Data read from a parsed document: frontmatter and headings.

#[test]
fn frontmatter_as_json() {
    let doc = oxmark::parse("---\ntitle: Hello\ntags: [a, b]\ncount: 3\n---\n\n# Hi\n");
    assert_eq!(
        doc.frontmatter_json().as_deref(),
        Some(r#"{"title":"Hello","tags":["a","b"],"count":3}"#)
    );
    assert_eq!(oxmark::parse("# Hi\n").frontmatter_json(), None);
}

#[test]
fn headings_for_a_table_of_contents() {
    let doc = oxmark::parse("# Title\n\nText\n\n## Getting *started* {#start}\n\n::note\n### Inside\n::\n\n## Hello `code`\n");
    let headings: Vec<_> = doc
        .headings()
        .into_iter()
        .map(|h| (h.level, h.id.map(str::to_owned), h.text))
        .collect();
    assert_eq!(
        headings,
        [
            (1, Some("title".to_owned()), "Title".to_owned()),
            (2, Some("start".to_owned()), "Getting started".to_owned()),
            (2, Some("hello-code".to_owned()), "Hello code".to_owned()),
        ]
    );
}
