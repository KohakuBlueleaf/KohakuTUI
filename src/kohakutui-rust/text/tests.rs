//! Stage: text. Wrapping and Markdown against display width; streaming against the final render.

use proptest::prelude::*;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::source::{self, Row};
use super::{
    display_width, highlight, plain, render_markdown, wrap_code, wrap_spans, wrap_text, MdLine,
    MdStream,
};

const REPLY: &str = "# Plan\n\nHere is the plan for **the refactor**, step by step:\n\n\
1. Parse the `config` file\n2. Validate every field\n   - nested *item*\n3. Write it back\n\n\
```python\ndef main():\n    print(\"hi\")\n```\n\n\
| name | value |\n|------|-------|\n| a | 1 |\n| bb | 22 |\n\n\
> quoted line one\n> quoted line two\n\n\
混合中文與 English 的段落，用來測試寬字元的換行是否正確，而且不會切壞任何字。\n\n\
Final paragraph with a [link](https://example.com) and trailing text.\n";

/// The words of `line` that are set apart as keywords, and its comment.
fn marked(line: &str, lang: &str) -> (Vec<String>, String) {
    let spans = highlight::code(line, Some(lang));
    assert_eq!(spans.iter().map(|s| s.content.as_ref()).collect::<String>(), line);
    let of = |m: Modifier| {
        spans
            .iter()
            .filter(move |s| s.style.add_modifier.contains(m))
            .map(|s| s.content.to_string())
    };
    (of(Modifier::BOLD).collect(), of(Modifier::ITALIC).collect())
}

#[test]
fn code_sets_keywords_and_comments_apart_but_not_inside_text_or_names() {
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    let line = "    return x.import_, \"if # no\"  # when 真 if";
    assert_eq!(marked(line, "python"), (words(&["return"]), "# when 真 if".into()));
    assert_eq!(marked("fn a<'a>() { // it's", "rust"), (words(&["fn"]), "// it's".into()));
    assert_eq!(marked("Select a -- b", "sql"), (words(&["Select"]), "-- b".into()));
    assert_eq!(marked("echo $# http://if", "sh"), (words(&[]), "".into()));
    assert_eq!(marked("url: 'a' # b", "yaml title=x"), (words(&[]), "# b".into()));
    for line in ["return 1 # x", ""] {
        assert_eq!(highlight::code(line, None).len(), 1);
        assert_eq!(highlight::code(line, Some("nope")).len(), 1);
    }
    let fenced = render_markdown("```py\npass\n```\n", 40);
    let bold = fenced[0]
        .line
        .spans
        .iter()
        .find(|s| s.content == "pass")
        .unwrap();
    assert!(bold.style.add_modifier.contains(Modifier::BOLD), "{fenced:?}");
}

fn texts(lines: &[MdLine]) -> Vec<String> {
    lines.iter().map(|l| plain(&l.line)).collect()
}

/// Feeds `src` in `chunks`, flushing the way the scrollback flusher does, and returns the
/// flushed lines: on every push, the stable lines whose source starts at or after the offset.
fn stream_flush(src: &str, cuts: &[usize], widths: &[usize]) -> (Vec<MdLine>, MdStream) {
    let mut s = MdStream::new();
    let mut flushed = Vec::new();
    let mut src_off = 0;
    let mut last = 0;
    let mut bounds: Vec<usize> = cuts.iter().map(|c| c % (src.len() + 1)).collect();
    bounds.push(src.len());
    bounds.sort_unstable();
    for (i, b) in bounds.into_iter().enumerate() {
        let b = (b..=src.len()).find(|b| src.is_char_boundary(*b)).unwrap();
        if b <= last {
            continue;
        }
        s.push(&src[last..b]);
        last = b;
        let width = widths[i % widths.len()];
        flushed.extend(
            s.stable_lines(width)
                .into_iter()
                .filter(|l| l.src >= src_off),
        );
        src_off = s.stable_end();
    }
    s.finish();
    let width = widths[0];
    flushed.extend(
        s.stable_lines(width)
            .into_iter()
            .filter(|l| l.src >= src_off),
    );
    (flushed, s)
}

#[test]
fn wrap_breaks_at_spaces_and_trims_the_break() {
    let lines = wrap_text("alpha beta gamma delta", Style::default(), 11);
    let out: Vec<_> = lines.iter().map(plain).collect();
    assert_eq!(out, vec!["alpha beta", "gamma delta"]);
}

#[test]
fn wrap_never_splits_a_word_that_fits_on_the_next_line() {
    let lines = wrap_text("aaaa bbbbbbbb cc", Style::default(), 10);
    let out: Vec<_> = lines.iter().map(plain).collect();
    assert_eq!(out, vec!["aaaa", "bbbbbbbb", "cc"]);

    let mixed = wrap_text("中文 English words", Style::default(), 9);
    let out: Vec<_> = mixed.iter().map(plain).collect();
    assert_eq!(out, vec!["中文", "English", "words"]);
}

#[test]
fn wrap_splits_cjk_anywhere_and_never_exceeds_width() {
    let text = "這是一段很長的中文句子需要換行";
    for width in [3, 4, 7, 10] {
        let lines = wrap_text(text, Style::default(), width);
        for l in &lines {
            assert!(display_width(&plain(l)) <= width, "{width}: {:?}", plain(l));
        }
        let joined: String = lines.iter().map(plain).collect();
        assert_eq!(joined, text);
    }
}

#[test]
fn wrap_hard_splits_a_word_longer_than_the_width() {
    let lines = wrap_text("abcdefghij xy", Style::default(), 4);
    let out: Vec<_> = lines.iter().map(plain).collect();
    assert_eq!(out, vec!["abcd", "efgh", "ij", "xy"]);
}

#[test]
fn wrap_keeps_styles_across_a_word() {
    let bold = Style::default().add_modifier(ratatui::style::Modifier::BOLD);
    let spans = [Span::styled("he", bold), Span::raw("llo world")];
    let lines = wrap_spans(&spans, 6);
    assert_eq!(plain(&lines[0]), "hello");
    assert_eq!(lines[0].spans[0].style, bold);
    assert_eq!(plain(&lines[1]), "world");
}

#[test]
fn markdown_renders_blocks_with_markers_and_separators() {
    let out = texts(&render_markdown(REPLY, 80));
    assert_eq!(out[0], "Plan");
    assert_eq!(out[1], "");
    assert!(out.contains(&"1. Parse the config file".to_owned()), "{out:#?}");
    assert!(out.contains(&"   • nested item".to_owned()), "{out:#?}");
    assert!(out.contains(&"      print(\"hi\")".to_owned()), "{out:#?}");
    let quote = out.iter().position(|l| l == "▌ quoted line one").unwrap();
    assert_eq!(out[quote - 1], "", "the separator before a quote sits outside it");
    assert!(out.iter().any(|l| l.starts_with("name │ value")), "{out:#?}");
    assert!(out.contains(&"▌ quoted line one".to_owned()), "{out:#?}");
    // a link shows its name only: the URL rides on the text as an OSC 8 hyperlink
    assert!(out.iter().any(|l| l.contains("with a link and trailing")), "{out:#?}");
}

#[test]
fn markdown_lines_fit_the_width() {
    for width in [20, 33, 60] {
        for l in render_markdown(REPLY, width) {
            let text = plain(&l.line);
            assert!(display_width(&text) <= width, "{width}: {text:?}");
        }
    }
}

#[test]
fn a_table_too_wide_wraps_its_cells_and_loses_nothing() {
    let src = "| File | Change |\n| --- | --- |\n\
        | src/app/control.py | an empty notice is not shown any more |\n\
        | docs/a.md | 空的通知會佔一行，所以不顯示 |\n\
        | b.md | |\n";
    let rows = |src: &str, width| -> Vec<String> {
        let out = texts(&render_markdown(src, width));
        out.iter().map(|l| l.trim_end().to_owned()).collect()
    };
    assert_eq!(
        rows(src, 40),
        [
            "File               │ Change",
            "───────────────────┼────────────────────",
            "src/app/control.py │ an empty notice is",
            "                   │ not shown any more",
            "                   │",
            "docs/a.md          │ 空的通知會佔一行，",
            "                   │ 所以不顯示",
            "                   │",
            "b.md               │",
        ]
    );
    // narrower than the words: they break, still whole and side by side
    let narrow = rows("| abcdefgh | ijklmnop |\n| --- | --- |\n", 13);
    assert_eq!(narrow[..2], ["abcde │ ijklm", "fgh   │ nop"]);
}

#[test]
fn the_cells_of_a_table_stand_where_its_rule_says() {
    let src =
        "| Tide | m | when |\n| :-- | --: | :-: |\n| 高潮 | 12.5 | a |\n| low | 3 | night |\n";
    let out: Vec<_> = render_markdown(src, 40).into_iter().collect();
    let rows: Vec<String> = texts(&out).iter().map(|l| l.trim_end().into()).collect();
    assert_eq!(
        rows,
        [
            "Tide │    m │ when",
            "─────┼──────┼──────",
            "高潮 │ 12.5 │   a",
            "low  │    3 │ night",
        ]
    );
    // what stands before a cell is not part of it
    assert_eq!(source::text(&[Row::read(&out[3].line)], 0, usize::MAX), "low\t3\tnight");
}

#[test]
fn a_wrapped_line_of_code_goes_on_past_its_own_indentation() {
    let rows = |line: &str, width| -> Vec<String> {
        let rows = wrap_code(&[Span::raw(line)], width);
        rows.iter().map(plain).collect()
    };
    assert_eq!(rows("    a = one(two, three)", 16), ["    a = one(two,", "      three)"]);
    assert_eq!(rows("+  keep this one", 12), ["+  keep this", "     one"]);
    assert_eq!(rows("short", 12), ["short"]);
    // deep in a narrow place half of the width is left
    assert_eq!(rows("      ab cd ef", 8)[1..], ["    cd", "    ef"]);
    let long = "\t\tif a.very_long_name_that_breaks(everywhere) {  // 五六七八九十 end";
    for width in 9..60 {
        let rows = wrap_code(&[Span::raw(long)], width);
        assert!(rows.iter().all(|r| display_width(&plain(r)) <= width), "{width}");
        let read: Vec<Row> = rows.iter().map(Row::read).collect();
        assert_eq!(source::text(&read, 0, usize::MAX), long, "at width {width}");
    }
    let fenced = texts(&render_markdown("```\n  let a = one two\n```\n", 16));
    assert_eq!(fenced, ["    let a = one", "      two"]);
}

#[test]
fn markdown_tags_each_line_with_its_source_line_start() {
    let src = "one\ntwo\n\nthree\n";
    let lines = render_markdown(src, 40);
    let tags: Vec<_> = lines.iter().map(|l| (plain(&l.line), l.src)).collect();
    assert_eq!(
        tags,
        vec![
            ("one".into(), 0),
            ("two".into(), 4),
            ("".into(), 9),
            ("three".into(), 9)
        ]
    );
}

#[test]
fn stream_holds_back_the_partial_line_and_a_table_until_it_ends() {
    let mut s = MdStream::new();
    s.push("hello wor");
    assert_eq!(s.stable_end(), 0);
    assert_eq!(plain(&s.pending_lines(40)[0]), "hello wor");
    s.push("ld\n| a | b |\n|---|---|\n");
    assert_eq!(s.stable_end(), "hello world\n".len());
    s.push("| 1 | 2 |\n\nafter\n");
    assert_eq!(s.stable_end(), s.source().len());
}

#[test]
fn the_open_tail_keeps_the_blank_line_before_it() {
    let mut s = MdStream::new();
    s.push("first paragraph\n\nsecond par");
    let tail: Vec<String> = s.pending_lines(40).iter().map(plain).collect();
    assert_eq!(tail, vec!["", "second par"]);

    let mut code = MdStream::new();
    code.push("```\na\n\nb");
    let tail: Vec<String> = code.pending_lines(40).iter().map(plain).collect();
    assert_eq!(tail, vec!["b"], "a blank code line is already a stable code line");
}

#[test]
fn stream_does_not_hold_back_pipes_inside_a_code_fence() {
    let mut s = MdStream::new();
    s.push("```\n| not a table\n");
    assert_eq!(s.stable_end(), s.source().len());
}

#[test]
fn streamed_flush_of_the_reply_equals_its_final_render() {
    let (flushed, _) = stream_flush(REPLY, &[5, 17, 40, 41, 90, 130, 200, 260], &[60]);
    assert_eq!(texts(&flushed), texts(&render_markdown(REPLY, 60)));
}

proptest! {
    #[test]
    fn any_chunking_flushes_exactly_the_final_render(
        cuts in proptest::collection::vec(0usize..400, 0..24),
    ) {
        let (flushed, _) = stream_flush(REPLY, &cuts, &[48]);
        prop_assert_eq!(texts(&flushed), texts(&render_markdown(REPLY, 48)));
    }

    #[test]
    fn width_changes_mid_stream_flush_every_source_line_once(
        cuts in proptest::collection::vec(0usize..400, 1..24),
    ) {
        let (flushed, s) = stream_flush(REPLY, &cuts, &[30, 72, 45]);
        let mut starts: Vec<usize> = flushed.iter().map(|l| l.src).collect();
        starts.dedup();
        let mut sorted = starts.clone();
        sorted.sort_unstable();
        sorted.dedup();
        prop_assert_eq!(&starts, &sorted, "a source line was flushed twice or out of order");
        let final_starts: Vec<usize> = {
            let mut v: Vec<usize> = s.stable_lines(30).iter().map(|l| l.src).collect();
            v.dedup();
            v
        };
        prop_assert_eq!(starts, final_starts);
    }
}

#[test]
fn themes_resolve_roles_gems_and_literals_and_reduce_to_256_colours() {
    use super::theme::{parse_hex, Theme, SCHEMES};
    use ratatui::style::Color;

    for name in SCHEMES {
        let t = Theme::scheme(name, true).unwrap();
        for role in super::theme::ROLES {
            assert!(t.color(role).is_some(), "{name} lacks {role}");
        }
    }
    assert!(Theme::scheme("nope", true).is_none());

    let dark = Theme::scheme("kohaku-dark", true).unwrap();
    assert_eq!(dark.color("tool"), dark.color("sapphire"), "roles follow their gem");
    assert_eq!(dark.color("iolite-light"), parse_hex("#DDD0F0"));
    assert_eq!(dark.color("#102030"), Some(Color::Rgb(16, 32, 48)));
    assert_eq!(dark.color("nonsense"), None);

    let reduced = Theme::scheme("kohaku-dark", false).unwrap();
    assert!(matches!(reduced.color("tool"), Some(Color::Indexed(_))));
    assert_eq!(reduced.color("#000000"), Some(Color::Indexed(16)), "black is the cube origin");
    assert_eq!(reduced.color("#808080"), Some(Color::Indexed(244)), "mid grey uses the ramp");

    let custom = dark.with_overrides(&[
        ("accent".into(), "coral".into()),
        ("ok".into(), "#00ff00".into()),
    ]);
    assert_eq!(custom.color("accent"), custom.color("coral"));
    assert_eq!(custom.color("ok"), Some(Color::Rgb(0, 255, 0)));
    assert_eq!(parse_hex("#abc"), Some(Color::Rgb(0xaa, 0xbb, 0xcc)));
    assert_eq!(parse_hex("#ab"), None);
}

#[test]
fn bare_urls_are_found_without_trailing_punctuation_or_unopened_brackets() {
    use super::link::find_urls;
    let found = |t: &str| {
        find_urls(t)
            .into_iter()
            .map(|(a, b)| t[a..b].to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(found("see https://a.io/x."), vec!["https://a.io/x"]);
    assert_eq!(found("(docs: http://a.io/p?q=1)"), vec!["http://a.io/p?q=1"]);
    assert_eq!(
        found("wiki https://en.wikipedia.org/wiki/A_(b)!"),
        vec!["https://en.wikipedia.org/wiki/A_(b)"]
    );
    assert_eq!(found("two: https://a.io, https://b.io"), vec!["https://a.io", "https://b.io"]);
    assert!(found("xhttps://a.io and https:// and http").is_empty());
}

#[test]
fn only_known_schemes_without_control_characters_become_links() {
    use super::link::{id_of, linkable, mark, url};
    assert!(linkable("https://a.io") && linkable("mailto:x@y.z") && linkable("file:///tmp/a"));
    assert!(!linkable("javascript:alert(1)") && !linkable("vscode://x") && !linkable("https://"));
    assert!(!linkable("https://a.io/\x1b]8;;evil") && !linkable("https://a.io/x y"));
    // the mark round-trips to the same URL; an unlinkable URL gets no mark
    let id = id_of(mark("https://a.io/round").underline_color).unwrap();
    assert_eq!(url(id).as_deref(), Some("https://a.io/round"));
    assert_eq!(id_of(mark("ftp://a.io").underline_color), None);
}

#[test]
fn markdown_links_are_marked_and_their_url_written_only_as_text() {
    use super::link::{id_of, set_osc8, url};
    let linked = |lines: &[MdLine]| {
        lines
            .iter()
            .flat_map(|l| l.line.spans.iter())
            .filter_map(|s| {
                id_of(s.style.underline_color).map(|id| (s.content.to_string(), url(id).unwrap()))
            })
            .collect::<Vec<_>>()
    };
    let src = "Read [the docs](https://a.io/docs) or https://b.io/x. Not `https://c.io`.";
    let lines = render_markdown(src, 80);
    assert_eq!(texts(&lines), vec!["Read the docs or https://b.io/x. Not https://c.io."]);
    assert_eq!(
        linked(&lines),
        vec![
            ("the docs".to_owned(), "https://a.io/docs".to_owned()),
            ("https://b.io/x".to_owned(), "https://b.io/x".to_owned()),
        ],
        "code spans stay text"
    );
    // a wrapped link keeps its mark on every piece
    let lines = render_markdown("x [a long link text here](https://a.io/w)", 12);
    assert!(linked(&lines).len() >= 2 && linked(&lines).iter().all(|(_, u)| u == "https://a.io/w"));

    // written as text (plain output): no marks, the URL follows the name
    set_osc8(false);
    let lines = render_markdown("Read [the docs](https://a.io/docs).", 80);
    set_osc8(true);
    assert_eq!(texts(&lines), vec!["Read the docs (https://a.io/docs)."]);
    assert!(linked(&lines).is_empty());
}

#[test]
fn rows_read_back_as_their_source_whatever_the_width() {
    let line = "one  two   three\tfour \t five\u{3000}\u{3000}五六七八九十 a-word-longer-than-a-narrow-row end";
    for width in 6..80 {
        let rows: Vec<Row> = wrap_spans(&[Span::raw(line)], width)
            .iter()
            .map(Row::read)
            .collect();
        assert_eq!(source::text(&rows, 0, usize::MAX), line, "at width {width}");
    }
}

#[test]
fn a_wrapped_row_says_so_only_when_text_follows() {
    let rows = wrap_spans(&[Span::raw("a word   ")], 6);
    assert_eq!(rows.len(), 1);
    assert_eq!(Row::read(&rows[0]).wrapped, None);
    let far = format!("a word{}next", " ".repeat(200));
    let rows: Vec<Row> = wrap_spans(&[Span::raw(far.as_str())], 6)
        .iter()
        .map(Row::read)
        .collect();
    assert_eq!(source::text(&rows, 0, usize::MAX), far, "a gap wider than the row");
    let rows = wrap_spans(&[Span::raw("a word next")], 6);
    assert_eq!(Row::read(&rows[0]).wrapped.as_deref(), Some(" "));
    assert_eq!(Row::read(&rows[1]).wrapped, None);
}

/// WCAG contrast ratio of two RGB colours.
fn contrast(a: ratatui::style::Color, b: ratatui::style::Color) -> f64 {
    let luminance = |c| {
        let ratatui::style::Color::Rgb(r, g, b) = c else {
            panic!("not an RGB colour: {c:?}")
        };
        let part = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn layers_are_distinct_and_readable_in_every_scheme_and_absent_in_terminal() {
    use super::theme::{Theme, SCHEMES};
    use ratatui::style::Color;

    for name in SCHEMES.iter().filter(|n| **n != "terminal") {
        let t = Theme::scheme(name, true).unwrap();
        let layers = ["surface", "raised"].map(|role| t.color(role).unwrap());
        for layer in layers {
            let ratio = contrast(t.color("text").unwrap(), layer);
            assert!(ratio >= 4.0, "{name}: text on {layer:?} is {ratio:.1}");
        }
        let reduced = Theme::scheme(name, false).unwrap();
        assert_ne!(
            reduced.color("surface"),
            reduced.color("raised"),
            "{name} loses a layer in 256 colours"
        );
        assert_ne!(layers[0], layers[1]);
    }
    let plain = Theme::scheme("terminal", true).unwrap();
    assert_eq!(plain.color("surface"), Some(Color::Reset));
    assert_eq!(plain.color("raised"), Some(Color::Reset));
}

#[test]
fn no_row_starts_with_closing_punctuation_or_ends_with_an_opening_bracket() {
    let texts = [
        "先看計畫，再動手。他說：「好的，馬上開始！」然後（大概兩分鐘後）就完成了……對吧？",
        "設定檔在 config.toml，改完要重開。用 kt-ui（全螢幕）比較清楚；中文,英文 mixed (好)嗎?",
        "これは「テスト」です。ファイルっていう言葉、ちょっと長いー。",
        "https://example.com/a-very-long-address-without-any-break，後面還有字。",
    ];
    let closing = |c: char| "，。、：；！？）」…ーっょ,?".contains(c);
    let opening = |c: char| "「（(".contains(c);
    for text in texts {
        for width in 8..70 {
            let lines = wrap_spans(&[Span::raw(text)], width);
            let rows: Vec<String> = lines.iter().map(plain).collect();
            for (i, row) in rows.iter().enumerate() {
                assert!(display_width(row) <= width, "{width}: {rows:?}");
                assert!(i == 0 || !row.starts_with(closing), "{width}: {rows:?}");
                assert!(i + 1 == rows.len() || !row.ends_with(opening), "{width}: {rows:?}");
            }
            let read: Vec<Row> = lines.iter().map(Row::read).collect();
            assert_eq!(source::text(&read, 0, usize::MAX), text, "at width {width}");
        }
    }
}

#[test]
fn punctuation_keeps_only_what_belongs_to_it() {
    let rows = |text: &str, width| -> Vec<String> {
        wrap_spans(&[Span::raw(text)], width)
            .iter()
            .map(plain)
            .collect()
    };
    // it takes one character along, not the whole sentence, and each side still breaks
    assert_eq!(rows("一二三四，五六", 8), ["一二三", "四，五六"]);
    assert_eq!(rows("一二三（四五", 8), ["一二三", "（四五"]);
    // a name with a dot in it is no sentence end
    assert_eq!(rows("看看文.txt", 6), ["看看文", ".txt"]);
    // the punctuation may be in another style
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let styled = [Span::styled("一二三四", bold), Span::raw("。")];
    let lines = wrap_spans(&styled, 8);
    assert_eq!(lines.iter().map(plain).collect::<Vec<_>>(), ["一二三", "四。"]);
    // more of it than fits is split, not looped over
    assert_eq!(rows("。。。。。。", 4).concat(), "。。。。。。");
    assert_eq!(rows("（（（（", 1).concat(), "（（（（");
}

#[test]
fn quiet_words_of_the_kohaku_schemes_are_readable_and_keep_their_order() {
    use super::theme::Theme;

    for name in ["kohaku-dark", "kohaku-light"] {
        let scheme = Theme::scheme(name, true).unwrap();
        for ground in ["surface", "raised", "user_bg", "focus_bg"] {
            let on =
                |role: &str| contrast(scheme.color(role).unwrap(), scheme.color(ground).unwrap());
            let faint = on("faint");
            assert!(faint >= 4.5, "{name}: faint on {ground}: {faint:.2}");
            assert!(on("text") > on("muted") && on("muted") > faint, "{name}: order on {ground}");
        }
    }
}

#[test]
fn gem_words_of_the_light_schemes_take_an_ink_that_reads_and_marks_keep_the_gem() {
    use super::theme::{Theme, SCHEMES};
    use ratatui::style::Color;

    let gems = [
        "iolite",
        "sapphire",
        "taaffeite",
        "aquamarine",
        "amber",
        "coral",
        "sage",
    ];
    let grounds = ["surface", "raised", "user_bg", "focus_bg", "selection_bg"];
    for name in SCHEMES {
        let scheme = Theme::scheme(name, true).unwrap();
        let light = ["kohaku-light", "colorblind-light"].contains(name);
        for gem in gems {
            let own = scheme.color(gem).unwrap();
            let ink = scheme.written(own, "w");
            for mark in ["●", "✓", "│", "█", "⠋"] {
                assert_eq!(scheme.written(own, mark), own, "{name}: {mark} in {gem}");
            }
            if !light {
                assert_eq!(ink, own, "{name}: {gem} has no ink");
                continue;
            }
            let on = grounds.map(|g| scheme.color(g).unwrap());
            for ground in on.into_iter().chain([Color::Rgb(255, 255, 255)]) {
                let ratio = contrast(ink, ground);
                assert!(ratio >= 4.5, "{name}: {gem} on {ground:?}: {ratio:.2}");
            }
        }
    }

    for truecolor in [true, false] {
        let scheme = Theme::scheme("kohaku-light", truecolor).unwrap();
        let sage = scheme.color("ok").unwrap();
        let ink = scheme.written(sage, "d");
        assert_ne!(ink, sage);
        assert_eq!(scheme.runs(sage, "✓ done。"), [(sage, "✓"), (ink, " done。")]);
        assert_eq!(scheme.runs(sage, ""), [(sage, "")]);
    }
    let own = [("ok".into(), "#00ff00".into())];
    let custom = Theme::scheme("kohaku-light", true)
        .unwrap()
        .with_overrides(&own);
    let green = custom.color("ok").unwrap();
    assert_eq!(custom.written(green, "w"), green, "a colour the user chose stays");
}
