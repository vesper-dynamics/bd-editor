//! Pure cell geometry for trusted prompt markup and editable text.
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Count display cells in a trusted prompt, ignoring CSI and OSC markup.
pub fn visible_width(s: &str) -> usize {
    let mut chars = s.chars();
    let mut visible = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next() == Some('\\')) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            _ if !c.is_control() => visible.push(c),
            _ => {}
        }
    }
    visible.width()
}

#[test]
fn counts_cells_not_control_bytes() {
    assert_eq!(
        visible_width("\x1b]0;title\x07\x1b[31m界e\u{301}\x1b[0m"),
        3
    );
}

/// Rendered rows and caret position within those rows.
pub struct Layout {
    /// Wrapped rows including prompt and styling sequences.
    pub lines: Vec<String>,
    /// Zero-based caret column in display cells.
    pub x: usize,
    /// Zero-based caret row before scrolling.
    pub y: usize,
}

/// Wrap graphemes at the requested cell width. Index the cursor and style
/// table by UTF-8 byte offset. Supply only trusted terminal styles.
pub fn layout(prompt: &str, text: &str, cursor: usize, width: usize, colors: &[&str]) -> Layout {
    walk(prompt, text, cursor, width, colors, |_, _, _, _| {})
}

/// Resolve zero-based cells to a grapheme boundary. The same pass is used
/// for drawing and hit testing so prompt markup and wrapping cannot diverge.
pub fn hit_test(prompt: &str, text: &str, width: usize, row: usize, col: usize) -> Option<usize> {
    let mut hit = None;
    walk(prompt, text, 0, width, &[], |y, x, cells, offset| {
        if y == row && (x..x + cells).contains(&col) {
            hit = Some(offset);
        }
    });
    hit
}

fn walk(
    prompt: &str,
    text: &str,
    cursor: usize,
    width: usize,
    colors: &[&str],
    mut visit: impl FnMut(usize, usize, usize, usize),
) -> Layout {
    let mut lines = Vec::new();
    let mut col = visible_width(prompt);
    let mut line = prompt.to_owned();
    // Unusually long prompts get a compact fallback. Normal PS1 and Starship
    // prompts remain inline and are never re-evaluated during a redraw.
    if col >= width {
        // Never split an arbitrary ANSI prompt sequence mid-style.
        // A compact prompt avoids the ambiguous pending-wrap column.
        line = "› ".into();
        col = 2;
    }
    let mut position = None;
    let mut active = "";
    for (index, g) in text.grapheme_indices(true) {
        let glyph = if g == "\t" { "    " } else { g };
        let cells = glyph.width();
        if col + cells > width && g != "\n" {
            if !active.is_empty() {
                line.push_str("\x1b[0m");
                active = ""
            }
            lines.push(line);
            line = String::new();
            col = 0;
        }
        visit(lines.len(), col, cells.max(1), index);
        if index >= cursor && position.is_none() {
            position = Some((lines.len(), col))
        }
        let style = colors.get(index).copied().unwrap_or("");
        if style != active {
            if !active.is_empty() {
                line.push_str("\x1b[0m")
            }
            line.push_str(style);
            active = style;
        }
        if g == "\n" {
            if !active.is_empty() {
                line.push_str("\x1b[0m");
                active = ""
            }
            lines.push(line);
            line = String::new();
            col = 0
        } else {
            line.push_str(glyph);
            col += cells
        }
    }
    if !active.is_empty() {
        line.push_str("\x1b[0m")
    }
    visit(lines.len(), col, 1, text.len());
    let (y, x) = position.unwrap_or((lines.len(), col));
    lines.push(line);
    Layout { lines, x, y }
}

#[test]
fn wraps_wide_graphemes_and_explicit_newlines() {
    let v = layout("> ", "a界b\nc", 4, 4, &[]);
    assert_eq!(v.lines, ["> a", "界b", "c"]);
    assert_eq!((v.x, v.y), (2, 1));
}

#[test]
fn pointer_maps_only_real_cells_of_the_editable_text() {
    let hit = |y, x| hit_test("\x1b[32m> \x1b[0m", "a界e\u{301}\n\tb", 4, y, x);
    assert_eq!(hit(0, 1), None);
    assert_eq!(hit(0, 2), Some(0));
    assert_eq!(hit(1, 0), Some(1));
    assert_eq!(hit(1, 1), Some(1));
    assert_eq!(hit(1, 2), Some(4));
    assert_eq!(hit(1, 3), Some(7));
    assert_eq!(hit(2, 3), Some(8));
    assert_eq!(hit(3, 1), Some(10));
    assert_eq!(hit(3, 2), None);
}
