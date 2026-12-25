//! Stage: term. Lines and frames against what a terminal emulator (vt100) shows afterwards:
//! its scrollback plus its screen.

use ratatui::buffer::Buffer;
use ratatui::text::Line;

use super::{Answers, Backend, History, Term, Terminal, TestScreen};

/// A terminal of `cols`×`rows` with the cursor at `start_row`, using `history`.
fn term(cols: u16, rows: u16, start_row: u16, history: History) -> (Term, TestScreen) {
    let screen = TestScreen::new(cols, rows);
    let mut s = screen.clone();
    for _ in 0..start_row {
        std::io::Write::write_all(&mut s, b"shell\r\n").unwrap();
    }
    let mut t = Term::open(&Backend::Test(screen.clone())).unwrap();
    t.history = history;
    (t, screen)
}

fn frame(t: &mut Term, lines: &[&str]) {
    t.begin_frame().unwrap();
    t.set_viewport(lines.len() as u16).unwrap();
    let area = t.area();
    let mut buf = Buffer::empty(area);
    for (i, l) in lines.iter().enumerate() {
        buf.set_line(0, area.y + i as u16, &Line::from(*l), area.width);
    }
    t.draw(&buf, None).unwrap();
    t.end_frame().unwrap();
}

fn insert(t: &mut Term, lines: &[String]) {
    let lines: Vec<Line<'static>> = lines.iter().map(|l| Line::from(l.clone())).collect();
    t.begin_frame().unwrap();
    t.insert_history(&lines).unwrap();
    t.end_frame().unwrap();
}

/// Streams 25 history lines in uneven batches under a 2-row viewport, redrawing between.
fn stream_history(history: History, start_row: u16) -> (Vec<String>, TestScreen) {
    let (mut t, screen) = term(30, 8, start_row, history);
    frame(&mut t, &["› typing", "footer"]);

    let all: Vec<String> = (0..25).map(|i| format!("history {i:02}")).collect();
    let mut i = 0;
    for batch in [1, 3, 1, 7, 2, 11] {
        insert(&mut t, &all[i..i + batch]);
        frame(&mut t, &["› typing", "footer"]);
        i += batch;
    }
    (all, screen)
}

fn assert_history_then_viewport(all: &[String], screen: &TestScreen, shell_rows: usize) {
    let shown = screen.history();
    let body: Vec<&String> = shown.iter().filter(|l| l.starts_with("history")).collect();
    assert_eq!(body.len(), all.len(), "every line exactly once: {shown:#?}");
    assert!(body.iter().zip(all).all(|(a, b)| *a == b), "in order: {shown:#?}");
    assert_eq!(&shown[shown.len() - 2..], ["› typing", "footer"], "{shown:#?}");
    assert_eq!(shown.iter().filter(|l| *l == "shell").count(), shell_rows);
}

#[test]
fn region_history_lands_in_scrollback_once_and_in_order() {
    let (all, screen) = stream_history(History::Region, 0);
    assert_history_then_viewport(&all, &screen, 0);
    let visible = screen.screen();
    assert_eq!(visible[6..], ["› typing", "footer"], "viewport pinned to the bottom");
}

/// A terminal that is slow to say where its cursor is: the app begins at the bottom, and no empty
/// rows are left above it once that is known.
#[test]
fn the_app_moves_up_to_where_the_cursor_was_when_that_is_heard_late() {
    let cases = [
        // rows of the shell, lines written before the answer, column of the cursor
        (0, 0, 0),
        (3, 0, 0),
        (3, 1, 0),
        (3, 4, 0),
        (3, 9, 0),
        (7, 3, 0),
        (3, 2, 5),
    ];
    for (shell, lines, col) in cases {
        for history in [History::Region, History::Reprint] {
            let what = format!("{shell} rows, {lines} lines, column {col}, {history:?}");
            let (mut t, screen) = term(30, 8, shell, history);
            t.unplaced();
            frame(&mut t, &["› typing", "footer"]);
            let first: Vec<_> = (0..lines).map(|i| format!("history {i}")).collect();
            insert(&mut t, &first);
            frame(&mut t, &["› typing", "footer"]);

            let terminal = Terminal::default();
            t.answered(Answers { terminal, cursor: Some((col, shell)) }, false)
                .unwrap();
            frame(&mut t, &["› typing", "footer"]);
            insert(&mut t, &["history last".to_owned()]);
            frame(&mut t, &["› typing", "footer"]);

            let mut expected = vec!["shell".to_owned(); shell.into()];
            expected.extend((col > 0).then(String::new));
            // empty rows that left the screen before the answer stay in the scrollback
            let row = shell + u16::from(col > 0);
            let gone = (1 + lines as u16).saturating_sub(row).min(7 - row);
            expected.extend(vec![String::new(); gone.into()]);
            expected.extend(first);
            expected.extend(["history last", "› typing", "footer"].map(str::to_owned));
            let shown = screen.history();
            assert_eq!(shown, expected, "{what}");
        }
    }
}

/// In full screen nothing is moved, and the main screen goes on below the shell.
#[test]
fn full_screen_opened_before_the_cursor_is_known_is_left_below_the_shell() {
    let (mut t, screen) = term(30, 8, 3, History::Region);
    t.unplaced();
    t.enter_fullscreen().unwrap();
    frame(&mut t, &["page"]);
    let terminal = Terminal::default();
    t.answered(Answers { terminal, cursor: Some((0, 3)) }, false)
        .unwrap();
    assert_eq!(screen.screen()[0], "page");
    t.leave_fullscreen().unwrap();
    insert(&mut t, &["written".to_owned()]);
    t.close().unwrap();
    assert_eq!(screen.screen()[..4], ["shell", "shell", "shell", "written"]);
}

#[test]
fn region_history_keeps_the_shell_output_above_it() {
    let (all, screen) = stream_history(History::Region, 3);
    assert_history_then_viewport(&all, &screen, 3);
}

#[test]
fn reprint_history_gives_the_same_scrollback() {
    let (all, screen) = stream_history(History::Reprint, 2);
    assert_history_then_viewport(&all, &screen, 2);
}

#[test]
fn a_viewport_taller_than_the_free_rows_scrolls_the_screen_up() {
    let (mut t, screen) = term(30, 8, 6, History::Region);
    frame(&mut t, &["a", "b", "c", "d"]);
    let visible = screen.screen();
    assert_eq!(visible[4..], ["a", "b", "c", "d"]);
    assert_eq!(screen.history().iter().filter(|l| *l == "shell").count(), 6);
}

#[test]
fn fullscreen_round_trip_restores_the_inline_screen() {
    let (mut t, screen) = term(30, 8, 0, History::Region);
    frame(&mut t, &["› inline"]);
    insert(&mut t, &["kept".to_owned()]);
    frame(&mut t, &["› inline"]);

    t.enter_fullscreen().unwrap();
    frame(&mut t, &["FULL SCREEN"; 8]);
    assert!(screen.screen().iter().all(|l| l == "FULL SCREEN"));

    t.leave_fullscreen().unwrap();
    frame(&mut t, &["› inline"]);
    let shown = screen.history();
    assert_eq!(shown, vec!["kept", "› inline"]);
    assert!(
        !shown.iter().any(|l| l.contains("FULL")),
        "the alternate screen leaves no trace"
    );
}

/// What `screen` holds after its terminal was made `cols`×`rows` and wrapped its rows anew.
fn rewrapped(screen: &TestScreen, cols: u16, rows: u16) -> TestScreen {
    let (row, col) = screen.cursor();
    let (width, shown) = (usize::from(cols), screen.screen());
    let above = screen.history().len().saturating_sub(shown.len());
    let mut lines: Vec<String> = Vec::new();
    let mut caret = (0, col);
    for (i, line) in screen.history().iter().enumerate() {
        if i == above + usize::from(row) {
            caret = (lines.len() + usize::from(col) / width, col % cols);
        }
        let chars: Vec<char> = line.chars().collect();
        lines.extend(chars.chunks(width).map(|c| c.iter().collect::<String>()));
        if chars.is_empty() {
            lines.push(String::new());
        }
    }
    let new = TestScreen::new(cols, rows);
    let top = lines.len().saturating_sub(usize::from(rows));
    let text = lines.join("\r\n");
    let place = format!("\x1b[{};{}H", caret.0 - top + 1, caret.1 + 1);
    std::io::Write::write_all(&mut new.clone(), (text + &place).as_bytes()).unwrap();
    new
}

fn frame_with_caret(t: &mut Term, lines: &[&str], caret: (u16, u16)) {
    t.begin_frame().unwrap();
    t.set_viewport(lines.len() as u16).unwrap();
    let area = t.area();
    let mut buf = Buffer::empty(area);
    for (i, l) in lines.iter().enumerate() {
        buf.set_line(0, area.y + i as u16, &Line::from(*l), area.width);
    }
    t.draw(&buf, Some((caret.0, area.y + caret.1))).unwrap();
    t.end_frame().unwrap();
}

#[test]
fn a_resize_keeps_every_finished_line_and_leaves_no_old_frame() {
    let live = ["thinking", "› typing", "footer"];
    let (mut t, screen) = term(30, 12, 2, History::Region);
    let all: Vec<String> = (0..60).map(|i| format!("history {i:02}")).collect();
    let mut said = all.chunks(10);
    insert(&mut t, said.next().unwrap());
    frame_with_caret(&mut t, &live, (4, 1));

    for (cols, rows) in [(20, 7), (30, 16), (12, 5), (40, 30), (30, 12)] {
        screen.set_size(cols, rows);
        t.resize(cols, rows).unwrap();
        insert(&mut t, said.next().unwrap());
        frame_with_caret(&mut t, &live, (4, 1));
        let shown = screen.history();
        assert_eq!(shown[shown.len() - 3..], live, "{cols}x{rows}: {shown:#?}");
    }
    let shown = screen.history();
    let body: Vec<&String> = shown.iter().filter(|l| l.starts_with("history")).collect();
    assert_eq!(body, all.iter().collect::<Vec<_>>());
    assert_eq!(shown.iter().filter(|l| *l == "footer").count(), 1, "{shown:#?}");
}

#[test]
fn a_terminal_that_wraps_its_rows_keeps_the_finished_lines_too() {
    let wide = "a live row over nearly the whole";
    let (mut t, screen) = term(32, 10, 0, History::Region);
    t.wraps = true;
    let all: Vec<String> = (0..9).map(|i| format!("history {i:02}")).collect();
    insert(&mut t, &all);
    frame_with_caret(&mut t, &[wide, "› a prompt of 22 columns", "footer"], (24, 1));

    let narrow = rewrapped(&screen, 15, 10);
    t.out = super::Out::Test(narrow.clone(), Vec::new());
    t.resize(15, 10).unwrap();
    frame_with_caret(&mut t, &["live", "› prompt", "footer"], (8, 1));
    let mut want = all;
    want.extend(["live", "› prompt", "footer"].map(str::to_owned));
    assert_eq!(narrow.history(), want);
}

#[test]
fn a_resize_in_full_screen_keeps_the_lines_of_the_main_screen() {
    let (mut t, screen) = term(30, 12, 0, History::Region);
    let all: Vec<String> = (0..20).map(|i| format!("history {i:02}")).collect();
    insert(&mut t, &all);
    frame_with_caret(&mut t, &["› inline", "footer"], (8, 0));

    t.enter_fullscreen().unwrap();
    frame(&mut t, &["FULL SCREEN"; 12]);
    screen.set_size(30, 6);
    t.resize(30, 6).unwrap();
    frame(&mut t, &["FULL SCREEN"; 6]);
    t.leave_fullscreen().unwrap();
    frame_with_caret(&mut t, &["› inline", "footer"], (8, 0));

    let mut want = all;
    want.extend(["› inline", "footer"].map(str::to_owned));
    assert_eq!(screen.history(), want);
}

#[test]
fn close_clears_the_viewport_and_keeps_history() {
    let (mut t, screen) = term(30, 8, 0, History::Region);
    insert(&mut t, &["done".to_owned()]);
    frame(&mut t, &["› composer", "footer"]);
    t.close().unwrap();
    assert_eq!(screen.history(), vec!["done"]);
    assert_eq!(screen.cursor(), (1, 0), "the shell continues right under the output");
}

#[test]
fn linked_cells_and_lines_are_wrapped_in_osc8_and_printed_without_the_mark() {
    use crate::text::link::{self, CLOSE};
    use ratatui::text::Span;
    let mut buf = Buffer::empty(ratatui::layout::Rect::new(0, 0, 12, 1));
    let line = Line::from(vec![
        Span::raw("go "),
        Span::styled("docs", link::style("https://a.io/d")),
    ]);
    buf.set_line(0, 0, &line, 12);
    let empty = Buffer::empty(buf.area);
    let mut out = Vec::new();
    super::screen::draw_cells(&mut out, empty.diff(&buf), None).unwrap();
    let out = String::from_utf8(out).unwrap();
    let id = link::id_of(link::mark("https://a.io/d").underline_color).unwrap();
    let open = format!("\x1b]8;id=kt{id};https://a.io/d\x1b\\");
    // one open before the link's first cell, one close after its last, nothing else linked
    assert_eq!(out.matches(&open).count(), 1, "{out:?}");
    assert_eq!(out.matches(CLOSE).count(), 1, "{out:?}");
    let (before, rest) = out.split_once(&open).unwrap();
    assert!(before.contains("go") && !before.contains('d'), "{out:?}");
    let (inside, _) = rest.split_once(CLOSE).unwrap();
    assert!(inside.contains('d') && inside.contains('s'), "{out:?}");
    // the mark is never printed as an underline colour (SGR 58)
    assert!(!out.contains("[58"), "{out:?}");

    let mut out = Vec::new();
    super::history::write_line(&mut out, &line, None).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains(&format!("{open}docs{CLOSE}")), "{out:?}");
}

#[test]
fn a_chosen_word_over_a_wide_one_colours_only_its_own_cells() {
    use ratatui::style::{Color, Style};
    use ratatui::text::Span;
    let (mut t, screen) = term(12, 2, 0, History::Region);
    let chosen = Style::new().bg(Color::Indexed(4));
    // the last cell of "root" lies on the first half of a wide character
    for (before, after) in [("可少", "ro"), ("abc少", "root"), ("可以", "r少")] {
        let mut show = |line: Line| {
            t.begin_frame().unwrap();
            t.set_viewport(1).unwrap();
            let mut buf = Buffer::empty(t.area());
            buf.set_line(0, buf.area.y, &line, 12);
            t.draw(&buf, None).unwrap();
            t.end_frame().unwrap();
        };
        show(Line::from(before));
        show(Line::from(vec![Span::styled(after, chosen), Span::raw(" x")]));
        let coloured: String = screen.cells()[0]
            .iter()
            .filter(|run| run.style.bg.is_some())
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(coloured, after, "over {before:?}");
        assert_eq!(screen.screen()[0].trim_end(), format!("{after} x"));
    }
}

#[test]
fn a_flush_that_fills_the_screen_keeps_its_last_line_when_the_viewport_is_gone() {
    let (mut t, screen) = term(30, 8, 0, History::Region);
    t.enter_fullscreen().unwrap();
    t.leave_fullscreen().unwrap();
    let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
    insert(&mut t, &lines);
    t.close().unwrap();
    let shown: Vec<String> = screen.history();
    assert_eq!(shown, lines);
}

#[test]
fn a_frame_is_seen_only_once_it_is_whole() {
    let (mut t, screen) = term(40, 8, 0, History::detect());
    frame(&mut t, &["first"]);
    let before = screen.screen();
    assert_eq!(before[0], "first");

    t.begin_frame().unwrap();
    t.set_viewport(2).unwrap();
    let mut buf = Buffer::empty(t.area());
    buf.set_line(0, t.area().y, &Line::from("second"), 40);
    t.draw(&buf, None).unwrap();
    assert_eq!(screen.screen(), before, "a frame in the making");
    t.end_frame().unwrap();
    assert_eq!(screen.screen()[0], "second");
}

/// The pixels a terminal with sixels shows, one per cell of 1 × 6 pixels: a character written
/// into a cell takes the picture away there.
#[derive(Default)]
struct Painted(std::collections::HashMap<(usize, usize), u32>);

impl Painted {
    fn read(&mut self, bytes: &[u8]) {
        let text = std::str::from_utf8(bytes).unwrap();
        let (mut at, mut x, mut y) = (0, 0, 0);
        while at < text.len() {
            let rest = &text[at..];
            if let Some(body) = rest.strip_prefix("\x1bP") {
                let end = body.find("\x1b\\").unwrap();
                self.sixel(&body[..end], x, y);
                at += end + 4;
            } else if let Some(body) = rest.strip_prefix("\x1b[") {
                let end = body.find(|c: char| ('@'..='~').contains(&c)).unwrap();
                match (&body[..end], &body[end..=end]) {
                    (place, "H") => {
                        let mut n = place.split(';').map(|n| n.parse::<usize>().unwrap() - 1);
                        (y, x) = (n.next().unwrap(), n.next().unwrap());
                    }
                    ("2", "J") => self.0.clear(),
                    _ => {}
                }
                at += end + 3;
            } else {
                let c = rest.chars().next().unwrap();
                self.0.remove(&(x, y));
                x += 1;
                at += c.len_utf8();
            }
        }
    }

    /// Every column of a strip is one full character in one colour.
    fn sixel(&mut self, body: &str, x: usize, y: usize) {
        let mut col = x;
        let mut colours = std::collections::HashMap::new();
        for part in body.split('#').skip(1) {
            let digits = part.find(|c: char| c != ';' && !c.is_ascii_digit());
            let (numbers, drawn) = part.split_at(digits.unwrap_or(part.len()));
            let n: Vec<u32> = numbers.split(';').map(|n| n.parse().unwrap()).collect();
            if let [n, 2, r, g, b] = n[..] {
                colours.insert(n, r << 16 | g << 8 | b);
                continue;
            }
            for c in drawn.chars() {
                match c {
                    '~' => _ = self.0.insert((col, y), colours[&n[0]]),
                    '?' | '$' => {}
                    other => panic!("{other} in {body:?}"),
                }
                col = if c == '$' { x } else { col + 1 };
            }
        }
    }
}

/// Moved, covered and uncovered, what is painted is what the marks on the screen ask for, and a
/// frame that changes nothing of it paints nothing.
#[test]
fn a_painted_picture_is_where_its_marks_are_and_nowhere_else() {
    use super::Pictures;
    use crate::picture::{at, Picture};

    // three colours a row, none twice in the picture, so that a strip has no runs
    let mut png_file = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_file, 3, 4);
    encoder.set_color(png::ColorType::Rgb);
    let pixels: Vec<u8> = (0..12u8)
        .flat_map(|i| [i * 20, 250 - i * 20, 100])
        .collect();
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    let picture = Picture::new(&png_file).unwrap();
    let rows = picture.rows((3, 4));
    let colour = |row: u16, col: u16| {
        let p = &pixels[usize::from(row * 3 + col) * 3..][..3];
        let percent = |v: u8| (u32::from(v) * 100 + 127) / 255;
        percent(p[0]) << 16 | percent(p[1]) << 8 | percent(p[2])
    };

    let (mut t, screen) = term(12, 8, 0, History::Region);
    let sixel = Some(Pictures::Sixel);
    t.told(&Terminal { pictures: sixel, cell: Some((1, 6)), ..Terminal::default() }, None);
    t.enter_fullscreen().unwrap();
    let mut painted = Painted::default();
    // where the picture starts, and a word over it
    let steps = [
        (0, 0, (0, 0, "")),
        (4, 2, (0, 0, "")),
        (4, 1, (5, 2, "over")),
        (4, 1, (5, 2, "over")),
        (4, 1, (0, 2, "next to")),
        (9, 6, (0, 0, "gone")),
        (12, 8, (0, 0, "")),
        (2, 3, (3, 3, "x")),
    ];
    for (step, (left, top, (x, y, word))) in steps.into_iter().enumerate() {
        screen.1.lock().unwrap().clear();
        t.begin_frame().unwrap();
        t.set_viewport(8).unwrap();
        let mut buf = Buffer::empty(t.area());
        for (i, row) in rows.iter().enumerate().take(8usize.saturating_sub(top)) {
            if left < 12 {
                buf.set_line(left, (top + i) as u16, &Line::from(row.clone()), 12 - left);
            }
        }
        buf.set_line(x, y, &Line::from(word), 12);
        t.draw(&buf, None).unwrap();
        t.end_frame().unwrap();

        let bytes = screen.1.lock().unwrap().clone();
        painted.read(&bytes);
        let cells = (0..8).flat_map(|y| (0..12).map(move |x| (x, y)));
        for (x, y) in cells {
            let mark = at(buf.cell((x, y)).unwrap().symbol());
            let got = painted.0.get(&(usize::from(x), usize::from(y))).copied();
            assert_eq!(got, mark.map(|m| colour(m.row, m.col)), "step {step} at {x}, {y}");
        }
        let strips = bytes.windows(2).filter(|w| w == b"\x1bP").count();
        assert!(step != 3 || strips == 0, "nothing changed: {strips} strips");
    }
    crate::picture::set_shown(None);
}

/// A terminal that draws lines two columns wide moves everything behind them.
#[test]
fn where_lines_are_wide_everything_stays_in_its_column() {
    use crate::text::narrow;
    let (mut t, screen) = term(30, 4, 0, History::Region);
    t.told(&Terminal { wide_lines: true, ..Terminal::default() }, None);
    insert(&mut t, &["─ done · a→b αβ 珠 end".to_owned()]);
    frame(&mut t, &["│ α now ▶ x"]);
    narrow::set_lines_are_wide(false);
    let bytes = String::from_utf8(screen.1.lock().unwrap().clone()).unwrap();
    assert!(!bytes.contains(['─', '·', '→', '│', '▶']), "{bytes:?}");
    // a letter that has no narrow form is followed by the column of the next one
    assert!(bytes.contains("α\x1b["), "{bytes:?}");
    assert_eq!(screen.history(), ["- done . a>b αβ 珠 end", "| α now > x"]);
}
