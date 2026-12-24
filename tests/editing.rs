//! Action traces exercise the editor without a terminal or a shell.
use Key::*;
use bd_editor::{Action, Candidate, Editor, Entry, Intent, Key, Line, Menu, Mode, Proposal};

fn feed(e: &mut Editor, l: &mut Line, key: Key) -> Intent {
    e.handle(l, key, "/project", false)
}
fn type_keys(e: &mut Editor, l: &mut Line, text: &str) {
    for c in text.chars() {
        assert_ne!(feed(e, l, Text(c.to_string())), Intent::Submit);
    }
}
fn entry(cmd: &str, status: u8) -> Entry {
    Entry {
        command: cmd.into(),
        status,
        directory: "/project".into(),
        timestamp: 10,
        elapsed_ms: 5,
    }
}

#[test]
fn search_is_ephemeral_and_enter_cannot_submit_a_match() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.history.remember(entry("echo first", 0));
    e.history.remember(entry("echo second", 1));
    type_keys(&mut e, &mut l, "ec");
    let revision = l.draft.revision();
    assert_eq!(feed(&mut e, &mut l, Control(18)), Intent::Redraw);
    type_keys(&mut e, &mut l, "scd");
    assert_eq!(l.draft.text(), "ec");
    feed(&mut e, &mut l, Escape);
    assert_eq!(l.draft.revision(), revision);
    feed(&mut e, &mut l, Control(18));
    feed(&mut e, &mut l, Control(21));
    type_keys(&mut e, &mut l, ":fail :cwd :cmd=echo :since=9 scd");
    assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Dismiss);
    assert_eq!(l.draft.text(), "echo second");
    assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Submit);
}
#[test]
fn private_and_failed_entries_do_not_ghost_and_acceptance_is_explicit() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.history.remember(entry(" secret", 0));
    e.history.remember(entry("echo acceptable test", 0));
    e.history.remember(entry("echo failed", 1));
    assert_eq!(e.history.entries().len(), 2);
    type_keys(&mut e, &mut l, "ec");
    assert_eq!(
        l.ghost(&e.preferences, &e.history, "/project"),
        Some("ho acceptable test")
    );
    assert_eq!(l.draft.text(), "ec");
    feed(&mut e, &mut l, Alt('f'));
    assert_eq!(l.draft.text(), "echo");
    feed(&mut e, &mut l, Right);
    assert_eq!(l.draft.text(), "echo acceptable test");
}
#[test]
fn selection_replacement_and_actor_undo_preserve_neighbors() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    l.draft.insert("echo 👩‍💻");
    feed(&mut e, &mut l, ShiftLeft);
    let p = Proposal::for_selection("hi".into(), &l.draft).unwrap();
    assert_eq!(p.before(), "👩‍💻");
    p.stage(&mut l.draft).unwrap();
    l.draft.insert(" > output");
    feed(&mut e, &mut l, Control(15));
    assert_eq!(l.draft.text(), "echo 👩‍💻 > output");
    assert!(p.stage(&mut l.draft).is_err());
}
#[test]
fn modal_paste_stays_literal_including_a_single_normal_key() {
    for mode in [Mode::Vi, Mode::Helix] {
        let (mut e, mut l) = (Editor::default(), Line::default());
        e.preferences.mode = mode;
        type_keys(&mut e, &mut l, "abc");
        feed(&mut e, &mut l, Escape);
        feed(&mut e, &mut l, Paste("x".into()));
        assert_eq!(l.draft.text(), "abcx");
        type_keys(&mut e, &mut l, "hd");
        if mode == Mode::Vi {
            type_keys(&mut e, &mut l, "d");
            assert_eq!(l.draft.text(), "");
        } else {
            assert_eq!(l.draft.text(), "abc");
        }
        type_keys(&mut e, &mut l, "u");
        assert_eq!(l.draft.text(), "abcx");
    }
}
#[test]
fn edit_keys_cannot_be_configured_to_submit() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.preferences
        .bindings
        .insert("alt-z".into(), Action::SelectAll);
    e.preferences.validate().unwrap();
    type_keys(&mut e, &mut l, "test");
    feed(&mut e, &mut l, Alt('z'));
    type_keys(&mut e, &mut l, "new");
    assert_eq!(l.draft.text(), "new");
    e.preferences
        .bindings
        .insert("ctrl-m".into(), Action::Ignore);
    assert!(e.preferences.validate().is_err());
}
#[test]
fn explicit_abbreviation_pairing_and_switching_saved_drafts() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.preferences.pairs = true;
    e.preferences
        .abbreviations
        .insert("ll".into(), "ls -la".into());
    type_keys(&mut e, &mut l, "ll");
    feed(&mut e, &mut l, Alt(' '));
    feed(&mut e, &mut l, Alt('s'));
    type_keys(&mut e, &mut l, " (ok)");
    assert_eq!(l.draft.text(), "ls -la (ok)");
    feed(&mut e, &mut l, Alt('n'));
    assert_eq!(l.draft.text(), "ls -la");
    feed(&mut e, &mut l, Alt('n'));
    assert_eq!(l.draft.text(), "ls -la (ok)");
}
#[test]
fn movement_preserves_display_column_through_short_lines() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    l.draft.insert("ab界c\nx\nabcd");
    feed(&mut e, &mut l, Up);
    assert_eq!(&l.draft.text()[l.draft.cursor()..], "\nabcd");
    feed(&mut e, &mut l, Up);
    assert_eq!(&l.draft.text()[l.draft.cursor()..], "c\nx\nabcd");
}
#[test]
fn cycling_and_dismissal_keep_the_human_suffix() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    l.draft.insert("ls fo /tmp");
    let menu = Menu::offer(
        &l.draft,
        3..5,
        ["fox", "folder"].map(|v| Candidate::new(v, "file")),
    )
    .unwrap();
    l.complete(menu, false);
    assert_eq!(l.draft.text(), "ls fox /tmp");
    feed(&mut e, &mut l, Control(9));
    assert_eq!(l.draft.text(), "ls folder /tmp");
    feed(&mut e, &mut l, Escape);
    assert_eq!(l.draft.text(), "ls fo /tmp");
}

#[test]
fn independent_prompts_cannot_share_offers_even_at_the_same_revision() {
    let (mut a, mut b) = (Line::default(), Line::default());
    for draft in [&mut a.draft, &mut b.draft] {
        draft.insert("echo old");
    }
    let p = Proposal::new("echo new".into(), &a.draft);
    let mut m = Menu::offer(&a.draft, 5..8, [Candidate::new("new", "option")]).unwrap();
    assert_eq!(a.draft.revision(), b.draft.revision());
    assert!(p.stage(&mut b.draft).is_err());
    assert!(!m.cycle(&mut b.draft, false));
    assert_eq!(b.draft.text(), "echo old");
    p.stage(&mut a.draft).unwrap();
    assert_eq!(a.draft.text(), p.command());
}

#[test]
fn hidden_suggestions_cannot_insert_extra_arguments() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.history.remember(entry("echo example && echo extra", 0));
    type_keys(&mut e, &mut l, "echo ex");
    l.set_hint_space(6);
    assert!(l.ghost(&e.preferences, &e.history, "/project").is_none());
    feed(&mut e, &mut l, Right);
    feed(&mut e, &mut l, WordRight);
    assert_eq!(l.draft.text(), "echo ex");
    l.set_hint_space(80);
    feed(&mut e, &mut l, Right);
    assert_eq!(l.draft.text(), "echo example && echo extra");
}

#[test]
fn combining_mark_on_space_does_not_trap_word_motion() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    type_keys(&mut e, &mut l, "a \u{301}b");
    feed(&mut e, &mut l, WordLeft);
    assert_eq!(l.draft.cursor(), 4);
    feed(&mut e, &mut l, WordLeft);
    assert_eq!(l.draft.cursor(), 0);
}

#[test]
fn popup_enter_chooses_a_candidate_before_submission() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.preferences.menu = bd_editor::MenuStyle::Ide;
    l.draft.insert("cat a");
    let menu = Menu::offer(
        &l.draft,
        4..5,
        ["a1", "a2"].map(|name| Candidate::new(name, "file")),
    )
    .unwrap();
    l.complete(menu, false);
    assert!(l.rows_at("> ", &e.preferences, &e.history, 80)[0].starts_with("      │› a1"));
    feed(&mut e, &mut l, Down);
    assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Redraw);
    assert_eq!(l.draft.text(), "cat a2");
    assert!(l.rows(&e.preferences, &e.history, 80).is_empty());
    assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Submit);
}

#[test]
fn search_arrows_follow_the_visible_rows_and_do_not_wrap() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    for n in 1..=6 {
        e.history.remember(entry(&format!("echo {n}"), 0));
    }
    let highlighted = |l: &Line, e: &Editor| {
        l.rows(&e.preferences, &e.history, 80)
            .into_iter()
            .enumerate()
            .find(|(_, row)| row.starts_with('›'))
            .unwrap()
    };
    feed(&mut e, &mut l, Control(18));
    let (row, text) = highlighted(&l, &e);
    assert_eq!(row, 4);
    assert!(text.contains("echo 6"));
    feed(&mut e, &mut l, Down);
    assert_eq!(highlighted(&l, &e).0, 4);
    feed(&mut e, &mut l, Up);
    assert_eq!(highlighted(&l, &e).0, 3);
    for _ in 0..6 {
        feed(&mut e, &mut l, Up);
    }
    assert!(highlighted(&l, &e).1.contains("echo 1"));
    feed(&mut e, &mut l, Down);
    assert_eq!(highlighted(&l, &e).0, 2);
    assert!(highlighted(&l, &e).1.contains("echo 2"));
    feed(&mut e, &mut l, Control(13));
    assert_eq!(l.draft.text(), "echo 2");
}

#[test]
fn metadata_limits_every_alternative_and_relative_time_is_stable() {
    let mut e = Editor::default();
    e.history.set_reference_time(90_000);
    for (text, status, stamp) in [
        ("docker old", 1, 100),
        ("docker new", 1, 89999),
        ("podman ok", 0, 89990),
        ("podman failed", 1, 89999),
    ] {
        let mut row = entry(text, status);
        row.timestamp = stamp;
        e.history.remember(row);
    }
    assert_eq!(
        e.history.matches("dkr | pdmn status:failed since:1d", "/"),
        [3, 1]
    );
    assert!(e.history.matches("since:🐧", "/").is_empty());
}

#[test]
fn history_window_tracks_selection_and_rejects_invisible_or_invalid_recall() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    for n in 0..12 {
        e.history.remember(entry(&format!("echo {n:02}"), 0));
    }
    feed(&mut e, &mut l, Control(18));
    let view = l.history_view(&e.history, 7).unwrap();
    assert_eq!((view.total, view.rows.len()), (12, 7));
    assert!(view.rows[6].selected);
    for _ in 0..8 {
        feed(&mut e, &mut l, Up);
    }
    assert!(l.history_view(&e.history, 3).unwrap().rows[0].selected);
    feed(&mut e, &mut l, Down);
    assert!(l.history_view(&e.history, 3).unwrap().rows[1].selected);
    assert!(l.history_view(&e.history, 0).unwrap().rows.is_empty());
    feed(&mut e, &mut l, Control(13));
    assert!(l.history_view(&e.history, 7).is_some());
    type_keys(&mut e, &mut l, ":cwd 04");
    let view = l.history_view(&e.history, 7).unwrap();
    assert_eq!((view.query, view.total), (":cwd 04", 1));
    assert_eq!(view.rows[0].highlights[0].start, 5);
    feed(&mut e, &mut l, Paste("bad\npaste".into()));
    let view = l.history_view(&e.history, 7).unwrap();
    assert!(view.error.is_some() && view.rows.is_empty());
    feed(&mut e, &mut l, Control(13));
    feed(&mut e, &mut l, Escape);
    assert_eq!(l.draft.text(), "");
}

#[test]
fn last_argument_cycles_only_the_inserted_range() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    let last = |s: &str| s.split_once(' ').map(|p| p.1.to_owned());
    l.draft.insert("echo ");
    l.insert_last_arg(&e.history, last);
    assert_eq!(l.draft.text(), "echo ");
    e.history.remember(entry("cmd older", 0));
    e.history.remember(entry("cmd 'two words'", 0));
    assert!(!entry(" hidden argument", 0).eligible());
    e.history.remember(entry(" hidden argument", 0));
    for expected in ["echo 'two words'", "echo older"] {
        assert_eq!(feed(&mut e, &mut l, Alt('.')), Intent::InsertLastArg);
        l.insert_last_arg(&e.history, last);
        assert_eq!(l.draft.text(), expected);
    }
    assert_eq!(e.handle(&mut l, Alt('.'), "/", true), Intent::Redraw);
}

#[test]
fn common_prefix_precedes_cycle_and_restores_original() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    l.draft.insert("cat c tail");
    l.draft.move_to(5, false);
    let menu = Menu::offer(
        &l.draft,
        4..5,
        ["café-1", "café-2"].map(|s| Candidate::new(s, "file")),
    )
    .unwrap();
    l.complete(menu, false);
    assert_eq!(l.draft.text(), "cat café- tail");
    assert!(!l.rows(&e.preferences, &e.history, 80).is_empty());
    feed(&mut e, &mut l, Control(9));
    assert_eq!(l.draft.text(), "cat café-1 tail");
    feed(&mut e, &mut l, Escape);
    assert_eq!(l.draft.text(), "cat c tail");
    assert_eq!(l.draft.cursor(), 5);
}

#[test]
fn grapheme_transpose_cut_forward_and_page_motion() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    l.draft.insert("a\u{301}👩‍💻");
    feed(&mut e, &mut l, Control(20));
    assert_eq!(l.draft.text(), "👩‍💻a\u{301}");
    l.draft.insert(" cut end");
    feed(&mut e, &mut l, Control(1));
    feed(&mut e, &mut l, CtrlDelete);
    assert_eq!(l.draft.text(), " cut end");
    feed(&mut e, &mut l, Alt('p'));
    assert_eq!(l.draft.text(), "👩‍💻a\u{301} cut end");
    let mut l = Line::default();
    l.draft.insert(&"x\n".repeat(15));
    feed(&mut e, &mut l, PageUp);
    assert_eq!(l.draft.cursor(), 10);
    feed(&mut e, &mut l, PageDown);
    assert_eq!(l.draft.cursor(), 30);
}

#[test]
fn page_history_uses_the_visible_capacity() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    for i in 1..=15 {
        e.history.remember(entry(&format!("echo {i}"), 0));
    }
    feed(&mut e, &mut l, Control(18));
    l.history_view(&e.history, 3);
    for key in [PageUp, PageUp, PageDown, Control(13)] {
        feed(&mut e, &mut l, key);
    }
    assert_eq!(l.draft.text(), "echo 12");
}

#[test]
fn prefix_recall_filters_matching_commands_and_restores_draft() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    for cmd in ["git status", "cargo test", "git diff", "git diff", "ls -la"] {
        e.history.remember(entry(cmd, 0));
    }
    type_keys(&mut e, &mut l, "git ");
    feed(&mut e, &mut l, Up);
    assert_eq!(l.draft.text(), "git diff");
    feed(&mut e, &mut l, Up);
    assert_eq!(l.draft.text(), "git status");
    feed(&mut e, &mut l, Down);
    assert_eq!(l.draft.text(), "git diff");
    feed(&mut e, &mut l, Down);
    assert_eq!(l.draft.text(), "git ");
    assert_eq!(l.draft.cursor(), 4);
    type_keys(&mut e, &mut l, "zzz");
    feed(&mut e, &mut l, Up);
    assert_eq!(l.draft.text(), "git zzz");
    assert!(l.draft.hint.contains("matching prefix"));
}

#[test]
fn kill_ring_cycles_earlier_kills_after_yank() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    type_keys(&mut e, &mut l, "first");
    feed(&mut e, &mut l, Control(21)); // KillLeft -> "first"
    type_keys(&mut e, &mut l, "second");
    feed(&mut e, &mut l, Control(21)); // KillLeft -> "second"
    feed(&mut e, &mut l, Alt('p')); // Yank -> "second"
    assert_eq!(l.draft.text(), "second");
    feed(&mut e, &mut l, Alt('o')); // YankPop -> "first"
    assert_eq!(l.draft.text(), "first");
    feed(&mut e, &mut l, Alt('o')); // wraps back -> "second"
    assert_eq!(l.draft.text(), "second");
}

#[test]
fn frecency_directories_rank_by_visits_recency_and_query() {
    let mut e = Editor::default();
    e.history.set_reference_time(100_000);
    for (cmd, dir, stamp) in [
        ("ls", "/work/old", 1_000),
        ("cargo check", "/work/weft", 99_900),
        ("cargo test", "/work/weft", 99_950),
        ("ls", "/work/docs", 99_990),
    ] {
        let mut row = entry(cmd, 0);
        row.directory = dir.into();
        row.timestamp = stamp;
        e.history.remember(row);
    }
    let top = e.history.directories("", "/work/docs", 5);
    assert_eq!(top[0].path, "/work/weft");
    assert_eq!(top[0].visits, 2);
    assert_eq!(top.last().unwrap().path, "/work/docs");
    let filtered = e.history.directories("weft", "/work/docs", 5);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].path, "/work/weft");
    assert!(!filtered[0].highlights.is_empty());
}

#[test]
fn vi_counts_find_text_objects_and_cursor_shapes() {
    use bd_editor::CursorShape;
    let (mut e, mut l) = (Editor::default(), Line::default());
    e.preferences.mode = Mode::Vi;
    assert_eq!(l.cursor_shape(Mode::Vi), CursorShape::Beam);
    type_keys(&mut e, &mut l, "echo \"hello world\" (one two)");
    feed(&mut e, &mut l, Escape);
    assert_eq!(l.cursor_shape(Mode::Vi), CursorShape::Block);
    type_keys(&mut e, &mut l, "ggf\"lci\"weft");
    assert_eq!(l.draft.text(), "echo \"weft\" (one two)");
    feed(&mut e, &mut l, Escape);
    type_keys(&mut e, &mut l, "f(lda(");
    assert_eq!(l.draft.text(), "echo \"weft\" ");
    type_keys(&mut e, &mut l, "gg2lrX");
    assert_eq!(l.draft.text(), "ecXo \"weft\" ");
    type_keys(&mut e, &mut l, "~");
    assert_eq!(l.draft.text(), "ecxo \"weft\" ");
    type_keys(&mut e, &mut l, "v");
    assert_eq!(l.cursor_shape(Mode::Vi), CursorShape::Underline);
}

#[test]
fn menu_live_filter_narrows_candidates_and_requires_explicit_submit() {
    let (mut e, mut l) = (Editor::default(), Line::default());
    l.draft.insert("git ");
    let menu = Menu::offer(
        &l.draft,
        4..4,
        [
            Candidate::new("status ", "working tree"),
            Candidate::new("checkout ", "switch branches"),
            Candidate::new("cherry-pick ", "apply commit"),
        ],
    )
    .unwrap();
    l.complete(menu, false);
    assert_eq!(feed(&mut e, &mut l, Control(6)), Intent::Redraw); // Ctrl+F filter mode
    type_keys(&mut e, &mut l, "pk");
    assert_eq!(l.draft.text(), "git cherry-pick ");
    assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Redraw); // first Enter chooses
    assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Submit); // second Enter submits
}

#[test]
fn local_suggestions_and_metadata_keep_recency_order() {
    let mut history = bd_editor::History::default();
    for (cmd, dir, status) in [
        ("echo old", "/project", 0),
        ("echo local", "/project", 0),
        ("echo away", "/away", 0),
        ("echo newest", "/away", 0),
        ("echo fail", "/project", 1),
        ("echo multi\nline", "/project", 0),
    ] {
        let mut row = entry(cmd, status);
        row.directory = dir.into();
        history.remember(row);
    }
    assert_eq!(history.suggest("ec", "/project"), Some("ho local"));
    assert_eq!(history.suggest("ec", "/other"), Some("ho newest"));
    assert_eq!(history.matches(":cwd :ok", "/project"), [5, 1, 0]);
    assert_eq!(history.matches("", "/project"), [5, 4, 3, 2, 1, 0]);
}

#[test]
fn independent_line_writer_invalidates_approval_without_submitting() {
    let mut line = Line::default();
    line.draft.insert("ab");
    let mut peer = line.peer();
    let stale = Proposal::new("old".into(), &line.draft);
    peer.edit(0, 1..1, "x").unwrap_err();
    peer.edit(peer.revision(), 1..1, "猫").unwrap();
    line.draft.insert("!");
    line.draft.select(0..2);
    peer.receive(&line).unwrap();
    assert!(line.merge_peer(&peer).unwrap());
    assert_eq!(line.draft.text(), "a猫b!");
    assert_eq!(line.draft.selection(), Some(0..5));
    assert!(!line.merge_peer(&peer).unwrap());
    assert!(stale.stage(&mut line.draft).is_err());
    let stale = Proposal::new("new".into(), &line.draft);
    peer.history(false).unwrap();
    line.merge_peer(&peer).unwrap();
    assert!(stale.stage(&mut line.draft).is_err());
    assert_eq!(line.draft.text(), "ab!");
    assert!(Line::default().merge_peer(&peer).is_err());
    assert_eq!(
        feed(&mut Editor::default(), &mut line, Control(13)),
        Intent::Submit
    );
}

#[test]
fn every_visible_completion_menu_owns_enter() {
    use bd_editor::MenuStyle::*;
    for style in [Columns, List, Description, Ide] {
        let (mut e, mut l) = (Editor::default(), Line::default());
        e.preferences.menu = style;
        l.draft.insert("ex");
        let menu = Menu::offer(
            &l.draft,
            0..2,
            [
                Candidate::new("examples/", "directory"),
                Candidate::new("exampletool ", "executable"),
            ],
        )
        .unwrap();
        l.complete(menu, false);
        assert_eq!(l.draft.text(), "example");
        assert!(
            l.rows(&e.preferences, &e.history, 80)
                .join(" ")
                .contains("Enter choose")
        );
        assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Redraw);
        assert_eq!(l.draft.text(), "examples/");
        assert_eq!(feed(&mut e, &mut l, Control(13)), Intent::Submit);
    }
}
