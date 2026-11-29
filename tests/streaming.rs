use oxmark::{parse, parse_with, render_html, Document, HtmlOptions, Options, StreamParser};

fn preview_html(parser: &mut StreamParser) -> String {
    render_html(&parser.preview(), &HtmlOptions::default())
}

const MIXED_MARKDOWN: &str = concat!(
    "---\r\n",
    "title: Café 🐈\r\n",
    "---\r\n\r\n",
    "## Café\r",
    "### Child\r\n\r\n",
    "A [reference][url] and notes[^b][^a][^b].\r\n",
    "Naïve Unicode.\r\n\r\n",
    "> Quote\r\n",
    ">\r\n",
    "> - [x] item\r\n",
    ">   - nested\r\n\r\n",
    "::card{title=before}\r\n",
    "---\r\n",
    "title: after\r\n",
    "---\r\n",
    "Component body\r\n\r\n",
    "#footer\r\n",
    "Footer\r\n",
    "::\r\n\r\n",
    "## Café {#café}\r\n\r\n",
    "[url]: /reference\r\n",
    "[^a]: Alpha\r\n",
    "[^b]: Beta",
);

#[test]
fn finish_matches_batch_ast_at_every_split() {
    let options = Options {
        nested_heading_ids: true,
        footnotes: true,
        ..Options::default()
    };
    let batch = parse_with(MIXED_MARKDOWN, &options);
    let html = render_html(&batch, &HtmlOptions::default());
    assert_eq!(batch.frontmatter.as_deref(), Some("title: Café 🐈"));
    assert_eq!(batch.footnotes.len(), 2);
    for expected in [
        "href=\"/reference\"",
        "<card title=\"after\">",
        "<blockquote>",
        "id=\"café\"",
        "id=\"café-1\"",
        "id=\"café-child\"",
    ] {
        assert!(html.contains(expected), "missing {expected:?} in {html}");
    }

    for options in [options, Options::commonmark(), Options::gfm()] {
        let batch = parse_with(MIXED_MARKDOWN, &options);
        // UTF-8 chunks split between characters, including between CR and LF.
        for offset in MIXED_MARKDOWN
            .char_indices()
            .map(|(offset, _)| offset)
            .chain([MIXED_MARKDOWN.len()])
        {
            let mut parser = StreamParser::new(options);
            parser.push(&MIXED_MARKDOWN[..offset]);
            drop(parser.preview());
            parser.push(&MIXED_MARKDOWN[offset..]);
            assert_eq!(parser.finish(), batch, "split at byte {offset}");
        }
    }
}

#[test]
fn preview_formats_open_inline_markup_and_accepts_real_closers() {
    for (open, close, expected) in [
        ("Some **strong", "**", "<strong>strong</strong>"),
        ("Some *emphasis", "*", "<em>emphasis</em>"),
        ("Some ~~strike", "~~", "<del>strike</del>"),
        ("Some `code", "`", "<code>code</code>"),
        ("Some ``code ` literal", "``", "<code>code ` literal</code>"),
    ] {
        let mut parser = StreamParser::default();
        parser.push(open);
        let html = preview_html(&mut parser);
        assert!(html.contains(expected), "{open:?} rendered as {html:?}");
        assert_eq!(preview_html(&mut parser), html);

        parser.push(close);
        parser.push(" text.");
        let markdown = format!("{open}{close} text.");
        assert_eq!(parser.preview(), parse(&markdown));
        assert_eq!(parser.finish(), parse(&markdown));
    }

    let mut parser = StreamParser::new(Options::commonmark());
    parser.push("Some ~~strike");
    assert_eq!(
        parser.preview(),
        parse_with("Some ~~strike", &Options::commonmark())
    );
}

#[test]
fn preview_defers_incomplete_link_destinations() {
    let mut parser = StreamParser::default();
    parser.push("Read [the guide](/doc");
    let html = preview_html(&mut parser);
    assert!(html.contains("the guide"), "{html}");
    assert!(!html.contains("href="), "{html}");

    parser.push("s) today.");
    assert_eq!(parser.preview(), parse("Read [the guide](/docs) today."));
    assert!(preview_html(&mut parser).contains("href=\"/docs\""));
}

#[test]
fn preview_closes_open_blocks_and_preserves_subsequent_input() {
    for (open, close, expected) in [
        (
            "Code\n\n```text\nexample",
            "\n```",
            "<code class=\"language-text\">example</code></pre>",
        ),
        ("::card\nBody", "\n::", "<card>Body</card>"),
    ] {
        let mut parser = StreamParser::default();
        parser.push(open);
        let html = preview_html(&mut parser);
        assert!(html.contains(expected), "{html}");

        parser.push(close);
        parser.push("\n\nAfter.");
        let markdown = format!("{open}{close}\n\nAfter.");
        assert_eq!(parser.preview(), parse(&markdown));
        assert_eq!(parser.finish(), parse(&markdown));
    }
}

#[test]
fn preview_updates_earlier_blocks_when_definitions_arrive() {
    let options = Options {
        footnotes: true,
        ..Options::default()
    };
    let prefix = "See [the guide][docs] and note[^n].\n\nNext paragraph.\n\n";
    let mut parser = StreamParser::new(options);
    parser.push(prefix);
    let html = preview_html(&mut parser);
    assert!(!html.contains("href="), "{html}");

    let definitions = "[docs]: /docs\n\n[^n]: The note.";
    parser.push(definitions);
    let markdown = format!("{prefix}{definitions}");
    assert_eq!(parser.preview(), parse_with(&markdown, &options));
    let html = preview_html(&mut parser);
    assert!(html.contains("href=\"/docs\""), "{html}");
    assert!(html.contains("id=\"fn-n\""), "{html}");
}

#[test]
fn previews_match_when_pushed_character_by_character() {
    let options = Options {
        footnotes: true,
        ..Options::default()
    };
    let mut parser = StreamParser::new(options);
    let markdown = format!("{MIXED_MARKDOWN}\r\n\r\nNull \0 and **unfinished");
    for (i, character) in markdown.char_indices() {
        let end = i + character.len_utf8();
        parser.push(&markdown[i..end]);

        let mut prefix = StreamParser::new(options);
        prefix.push(&markdown[..end]);
        assert_eq!(
            parser.preview(),
            prefix.preview(),
            "prefix ending at byte {end}"
        );
    }
    assert_eq!(parser.finish(), parse_with(&markdown, &options));
}

#[test]
fn finish_never_keeps_preview_markup_for_incomplete_input() {
    for markdown in [
        "",
        "Some **strong",
        "Some *emphasis",
        "Some ~~strike",
        "Some `code",
        "[label](/unfinished",
        "---\r\ntitle: unfinished",
        "::card\n---\ntitle: unterminated",
        "```\runclosed \0 fence",
        "nested [label](<unfinished",
    ] {
        let mut parser = StreamParser::default();
        parser.push(markdown);
        drop(parser.preview());
        parser.push("");
        let finished: Document<'static> = parser.finish();
        assert_eq!(finished, parse(markdown), "{markdown:?}");
    }
}

#[test]
fn preview_html_keeps_safe_rendering_defaults() {
    let mut parser = StreamParser::default();
    parser.push(concat!(
        "<img src=safe.png onerror=alert(1)>\n\n",
        "[safe](/docs) [unsafe](javascript:alert(1))\n\n",
        "::script\npreviewScript\n",
    ));
    let html = preview_html(&mut parser);
    assert!(html.contains("<img src=\"safe.png\">"), "{html}");
    assert!(html.contains("href=\"/docs\""), "{html}");
    for forbidden in ["onerror", "javascript:", "<script", "previewScript"] {
        assert!(!html.contains(forbidden), "{html}");
    }
}

#[test]
fn previews_complete_tables_without_committing_a_delimiter() {
    let mut parser = StreamParser::default();
    let header = "| **Name** | Value |";
    parser.push(header);
    let preview = preview_html(&mut parser);
    assert!(
        preview.contains("<th><strong>Name</strong></th>"),
        "{preview}"
    );
    assert!(preview.contains("<th>Value</th>"), "{preview}");

    parser.push("\n| :-- |");
    let preview = preview_html(&mut parser);
    assert!(preview.contains("<th>Value</th>"), "{preview}");

    parser.push(" --: |\n| A | B |");
    let markdown = "| **Name** | Value |\n| :-- | --: |\n| A | B |";
    assert_eq!(parser.preview(), parse(markdown));
    assert_eq!(parser.finish(), parse(markdown));

    let mut parser = StreamParser::default();
    parser.push(header);
    drop(parser.preview());
    assert_eq!(parser.finish(), parse(header));
}

#[test]
fn previews_close_nested_markup_and_leave_escaped_markers_literal() {
    let cases = [
        (
            "Some **bold *italic",
            "<strong>bold <em>italic</em></strong>",
        ),
        ("Some **bold*", "<strong>bold</strong>"),
        ("Some ~~strike~", "<del>strike</del>"),
        ("Some ``**inside code`", "<code>**inside code</code>"),
        (
            "Some :badge[**title",
            "<badge><strong>title</strong></badge>",
        ),
        ("Some \\*escaped", "Some *escaped"),
    ];
    for (source, expected) in cases {
        let mut parser = StreamParser::default();
        parser.push(source);
        let preview = preview_html(&mut parser);
        assert!(
            preview.contains(expected),
            "{source:?} rendered as {preview:?}"
        );
        assert_eq!(parser.finish(), parse(source));
    }
}

#[test]
fn a_provisional_definition_does_not_poison_the_inline_cache() {
    let mut parser = StreamParser::default();
    parser.push("Use [the guide][docs].\n\nNext paragraph.\n\n");
    assert!(!preview_html(&mut parser).contains("href="));
    parser.push("[docs]: /old");
    assert!(preview_html(&mut parser).contains("href=\"/old\""));
    parser.push("-new\n");
    let preview = preview_html(&mut parser);
    assert!(preview.contains("href=\"/old-new\""), "{preview}");
    parser.push("\nDone.");
    let markdown = "Use [the guide][docs].\n\nNext paragraph.\n\n[docs]: /old-new\n\nDone.";
    assert_eq!(parser.preview(), parse(markdown));
    assert_eq!(parser.finish(), parse(markdown));
}

#[test]
fn previews_resolve_complete_reference_images() {
    let options = Options::commonmark();
    let mut parser = StreamParser::new(options);
    parser.push("[alt]: /image.png\n\n![alt]");
    assert_eq!(
        parser.preview(),
        parse_with("[alt]: /image.png\n\n![alt]", &options)
    );
    let html = preview_html(&mut parser);
    assert!(
        html.contains("<img src=\"/image.png\" alt=\"alt\""),
        "{html}"
    );
}
