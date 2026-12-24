//! State scoped to one command. A recalled entry, suggestion or alternate
//! draft only enters the live buffer through a normal revisioned edit.
use crate::{
    Draft, History, Key, Menu, Mode, Preferences, keymap::Phase, modal::ModalState, search::Search,
};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthStr;

/// One prompt with its own overlays, recall cursor and alternate drafts.
#[derive(Default)]
pub struct Line {
    /// Active command. Alternatives become edits only when switched in.
    pub draft: Draft,
    pub(crate) phase: Phase,
    pub(crate) preferred: Option<usize>,
    pub(crate) menu: Option<Menu>,
    pub(crate) search: Option<Search>,
    pub(crate) branches: VecDeque<(String, usize)>,
    pub(crate) modal: ModalState,
    hint_space: Option<usize>,
    pub(crate) literal_quotes: bool,
    pub(crate) argument: Option<(usize, std::ops::Range<usize>, u64)>,
    pub(crate) last_yank: Option<(std::ops::Range<usize>, usize, u64)>,
    recall: Option<RecallState>,
}

struct RecallState {
    matches: Vec<usize>,
    pos: usize,
    saved: String,
    cursor: usize,
}

impl Line {
    /// Suppress automatic quote pairing when the host language gives an
    /// apostrophe a prefix meaning, such as a search expression.
    pub fn set_literal_quotes(&mut self, literal: bool) {
        self.literal_quotes = literal;
    }

    /// Discard cursors tied to an invalidated history snapshot. Keep the draft.
    pub fn forget_recall(&mut self) {
        self.search = None;
        self.argument = None;
        self.reset_recall();
    }

    /// A newly selected editing mode starts in its text insertion phase.
    pub fn enter_insert(&mut self) {
        self.phase = Phase::Insert;
        self.modal.clear();
    }

    /// Pointing never selects a menu item, accepts a hint or modifies text.
    pub fn point(&mut self, offset: usize) {
        if self.searching() || self.menu.is_some() {
            return;
        }
        self.argument = None;
        self.preferred = None;
        self.modal.clear();
        self.reset_recall();
        self.draft.move_to(offset, self.phase == Phase::Visual);
    }

    /// Whether the search overlay currently consumes input.
    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Borrow the current query and visible results. The host supplies the
    /// available row count and the snapshot used when opening search.
    pub fn history_view<'a>(
        &'a mut self,
        history: &'a History,
        capacity: usize,
    ) -> Option<crate::SearchView<'a>> {
        Some(self.search.as_mut()?.view(history, capacity))
    }

    /// Insert a host-tokenized word without executing or expanding it. A
    /// consecutive press replaces only our last insertion on this revision.
    pub fn insert_last_arg(&mut self, history: &History, word: impl Fn(&str) -> Option<String>) {
        let d = &mut self.draft;
        let (skip, span) = self
            .argument
            .take()
            .filter(|(_, range, rev)| *rev == d.revision() && range.end == d.cursor())
            .map_or_else(
                || (0, d.selection().unwrap_or(d.cursor()..d.cursor())),
                |(i, range, _)| (i, range),
            );
        for (i, item) in history.entries().iter().rev().enumerate().skip(skip) {
            if let Some(token) = word(&item.command) {
                let end = span.start + token.len();
                d.edit(span.clone(), &token);
                if d.cursor() == end && d.text().get(span.start..end) == Some(&token) {
                    self.argument = Some((i + 1, span.start..end, d.revision()));
                }
                return;
            }
        }
        d.hint = "No older argument".into();
        self.argument = Some((skip, span, d.revision()));
    }

    /// Apply the first or last choice and retain the menu only on success.
    pub fn complete(&mut self, mut menu: Menu, reverse: bool) {
        if menu.cycle(&mut self.draft, reverse) {
            self.menu = Some(menu);
        }
    }

    /// Describe mode, selection, saved drafts and transient feedback.
    pub fn status(&self, mode: Mode) -> String {
        let mut parts = vec![];
        let mode = self.phase.label(mode);
        if !mode.is_empty() {
            parts.push(mode.to_owned());
        }
        if self.draft.marked() {
            let count = self
                .draft
                .selection()
                .map_or(0, |r| self.draft.text()[r].chars().count());
            parts.push(format!("SELECT {count}"));
        }
        if !self.branches.is_empty() {
            parts.push(format!("{} saved", self.branches.len()));
        }
        if !self.draft.hint.is_empty() {
            parts.push(self.draft.hint.clone());
        }
        parts.join(" · ")
    }

    /// Compute overlay rows assuming no prompt prefix.
    pub fn rows(&self, prefs: &Preferences, history: &History, width: usize) -> Vec<String> {
        self.rows_at("", prefs, history, width)
    }

    /// Return search or menu rows with prompt-aware popup placement.
    pub fn rows_at(
        &self,
        prompt: &str,
        prefs: &Preferences,
        history: &History,
        width: usize,
    ) -> Vec<String> {
        if let Some(search) = &self.search {
            return search.rows(history);
        }
        match &self.menu {
            Some(menu) if prefs.menu == crate::MenuStyle::Ide => {
                menu.popup(prompt, self.draft.text(), width)
            }
            Some(menu) => menu.rows(prefs.menu, width),
            None => vec![],
        }
    }

    /// Set before rendering. Zero suppresses both display and acceptance.
    /// A host that never sets a limit is assumed to show the entire suffix.
    pub fn set_hint_space(&mut self, cells: usize) {
        self.hint_space = Some(cells);
    }

    /// Visible, acceptable history suffix for the current line, if any.
    pub fn ghost<'a>(
        &self,
        prefs: &Preferences,
        history: &'a History,
        cwd: &str,
    ) -> Option<&'a str> {
        if self.hint_space == Some(0)
            || !prefs.suggestions
            || self.draft.marked()
            || self.menu.is_some()
            || self.searching()
            || self.draft.cursor() != self.draft.text().len()
            || self.phase != Phase::Insert
        {
            return None;
        }
        let suffix = history.suggest(self.draft.text(), cwd)?;
        let cells = suffix.width();
        (cells > 0 && self.hint_space.is_none_or(|n| n >= cells)).then_some(suffix)
    }

    pub(crate) fn recall(&mut self, history: &History, up: bool) {
        let d = &mut self.draft;
        let entries = history.entries();
        if entries.is_empty() {
            if up {
                d.hint = "No recalled commands · /help history".into();
            }
            return;
        }
        if self.recall.is_none() {
            if !up {
                return;
            }
            let prefix = d.text().to_owned();
            let mut matches = Vec::new();
            let mut last: Option<&str> = None;
            for (idx, item) in entries.iter().enumerate() {
                if !prefix.is_empty() && !item.command.starts_with(&prefix) {
                    continue;
                }
                if last == Some(item.command.as_str()) {
                    continue;
                }
                last = Some(&item.command);
                matches.push(idx);
            }
            if matches.is_empty() {
                d.hint = "No recalled command matching prefix".into();
                return;
            }
            let pos = matches.len();
            self.recall = Some(RecallState {
                matches,
                pos,
                saved: prefix,
                cursor: d.cursor(),
            });
        }
        let Some(state) = self.recall.as_mut() else {
            return;
        };
        state.pos = if up {
            state.pos.saturating_sub(1)
        } else {
            (state.pos + 1).min(state.matches.len())
        };
        let next = state
            .matches
            .get(state.pos)
            .and_then(|&idx| entries.get(idx))
            .map_or(state.saved.as_str(), |e| &e.command);
        d.edit(0..d.text().len(), next);
        if state.pos == state.matches.len() && d.text() == state.saved {
            d.move_to(state.cursor, false);
        }
    }

    pub(crate) fn reset_recall(&mut self) {
        self.recall = None;
    }

    pub(crate) fn branch(&mut self, save: bool) {
        let d = &mut self.draft;
        let current = (d.text().to_owned(), d.cursor());
        if save {
            if self.branches.len() >= 8 {
                d.hint = "Eight saved drafts · switch with Alt+N".into();
                return;
            }
            self.branches.push_front(current);
            d.hint = "Saved draft · Alt+N switch".into();
        } else if let Some((text, cursor)) = self.branches.front() {
            d.edit(0..d.text().len(), text);
            if d.text() == text {
                d.move_to(*cursor, false);
                self.branches.pop_front();
                self.branches.push_back(current);
            }
        } else {
            d.hint = "Alt+S saves a draft".into();
        }
    }

    pub(crate) fn search_key(&mut self, key: Key, history: &History, cwd: &str) {
        if let Some(search) = &mut self.search
            && !search.handle(key, &mut self.draft, history, cwd)
        {
            self.search = None;
        }
    }
}
