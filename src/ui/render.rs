//! Drawing the palette and handling its keyboard. Layout follows upstream `docs/ui.md`: a header
//! row over a full-height list, a bottom bar with the primary action and Actions (Ctrl+K), and
//! everything inked at one alpha ramp over the scrim.

use super::TinycastApp;
use super::fonts;
use super::icons;
use super::model::{Act, Chord, Preview, Row, Screen};
use crate::features::catalog::{CommandId, IconSpec, Target};
use crate::features::clipboard_history::ClipKind;
use crate::i18n::tr;
use crate::theme::{self, Palette, radius, spacing};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Event, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
    text::{LayoutJob, TextFormat, TextWrapping},
};
use std::sync::Arc;

const MENU_ROW: f32 = 32.0;
const CALC_ROW: f32 = 92.0;
const EMOJI_CELL: f32 = 52.0;
const EMOJI_GAP: f32 = 4.0;
/// Segoe UI leaves more room under its glyphs than above them, so a line box centred on the header
/// reads low next to the icon glyph; lift header text by this much.
const TEXT_LIFT: f32 = 1.5;

/// Removes the first press of exactly this chord from the input queue.
fn take(i: &mut egui::InputState, chord: Chord) -> bool {
    let pos = i.events.iter().position(|e| match e {
        Event::Key { key, pressed: true, modifiers, .. } => {
            *key == chord.key && modifiers.ctrl == chord.ctrl && modifiers.shift == chord.shift && modifiers.alt == chord.alt
        }
        _ => false,
    });
    match pos {
        Some(p) => {
            i.events.remove(p);
            true
        }
        None => false,
    }
}

pub fn elided(painter: &egui::Painter, text: &str, font: FontId, color: Color32, max_width: f32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(text.replace(['\n', '\r', '\t'], " "), TextFormat::simple(font, color));
    job.wrap = TextWrapping { max_width: max_width.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    painter.layout_job(job)
}

pub fn keycap(painter: &egui::Painter, right: f32, center_y: f32, label: &str, palette: &Palette, filled: bool) -> f32 {
    let galley = painter.layout_no_wrap(label.to_string(), FontId::proportional(11.5), palette.text_secondary);
    let w = (galley.size().x + 10.0).max(18.0);
    let rect = Rect::from_min_size(Pos2::new(right - w, center_y - 9.0), Vec2::new(w, 18.0));
    if filled {
        painter.rect_filled(rect, radius::KEYCAP, palette.control_surface);
    } else {
        painter.rect_stroke(rect, radius::KEYCAP, Stroke::new(1.0, palette.border), StrokeKind::Inside);
    }
    painter.galley(rect.center() - galley.size() / 2.0, galley, palette.text_secondary);
    rect.left()
}

/// Keycaps right-aligned ending at `right`; returns the left edge.
pub fn keycaps(painter: &egui::Painter, right: f32, center_y: f32, caps: &[String], palette: &Palette, filled: bool) -> f32 {
    let mut x = right;
    for cap in caps.iter().rev() {
        x = keycap(painter, x, center_y, cap, palette, filled) - spacing::XXS;
    }
    x
}

pub(super) enum Click {
    Row(usize),
    Primary,
    ToggleMenu,
    MenuItem(usize),
    Compact(usize),
    Back,
}

impl TinycastApp {
    fn compact_commands(&self) -> Vec<CommandId> {
        self.config
            .appearance
            .compact_shortcuts
            .iter()
            .filter_map(|id| CommandId::from_id(id))
            .filter(|c| c.opens_screen())
            .take(4)
            .collect()
    }

    fn needs_confirm(&self, act: &Act) -> bool {
        match act {
            Act::OpenEntry(i) => match self.entries.get(*i).map(|e| &e.target) {
                Some(Target::System(a)) => a.needs_confirmation(),
                Some(Target::Command(CommandId::ClearClipboard)) => true,
                _ => false,
            },
            Act::ClipClearAll => true,
            _ => false,
        }
    }

    /// Runs action `index` of the selected row, through the confirmation gate.
    fn activate(&mut self, row_index: usize, action_index: usize) {
        let Some(row) = self.rows.get(row_index) else { return };
        let Some(action) = row.actions.get(action_index).cloned() else { return };
        let key = row.key.clone();
        let entry_id = row.entry_id.clone();
        if self.needs_confirm(&action.act) && self.confirm.as_ref() != Some(&(key.clone(), action_index)) {
            self.selection = row_index;
            self.confirm = Some((key, action_index));
            self.menu = None;
            return;
        }
        self.confirm = None;
        self.menu = None;
        self.run_act(action.act, entry_id);
        if self.visible {
            self.rows_dirty = true;
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if self.rows.is_empty() {
            return;
        }
        if (self.screen == Screen::Emoji || self.is_ext_grid()) && delta.abs() >= 1 && !self.grid.is_empty() {
            self.move_grid(delta);
            return;
        }
        let last = self.rows.len() as i32 - 1;
        let next = (self.selection as i32 + delta).clamp(0, last);
        self.selection = next as usize;
        self.selection_moved = true;
        self.scroll_to_selection = true;
        self.hover_armed = false;
        self.confirm = None;
    }

    /// Up/Down in the emoji grid: same column on the previous/next visual row.
    fn move_grid(&mut self, delta: i32) {
        let (row, col) = self.grid[self.selection.min(self.grid.len() - 1)];
        let horizontal = delta.abs() == 1 && self.grid_horizontal;
        let target = if horizontal {
            (self.selection as i32 + delta).clamp(0, self.grid.len() as i32 - 1) as usize
        } else {
            let wanted = row as i32 + delta.signum();
            if wanted < 0 {
                return;
            }
            let candidates: Vec<usize> = (0..self.grid.len()).filter(|&i| self.grid[i].0 == wanted as usize).collect();
            match candidates.iter().min_by_key(|&&i| (self.grid[i].1 as i32 - col as i32).abs()) {
                Some(&i) => i,
                None => return,
            }
        };
        self.selection = target;
        self.selection_moved = true;
        self.scroll_to_selection = true;
        self.hover_armed = false;
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.rows_dirty {
            self.rebuild_rows_if_needed();
        }
        let row_actions: Vec<(usize, Chord)> = self
            .rows
            .get(self.selection)
            .map(|r| r.actions.iter().enumerate().filter_map(|(i, a)| a.chord.map(|c| (i, c))).collect())
            .unwrap_or_default();
        let compact = self.is_compact();
        let query_empty = self.query.is_empty();
        let menu_len = self.rows.get(self.selection).map(|r| r.actions.len()).unwrap_or(0);
        let form = self.is_form_screen();
        let textarea = self.textarea_focused;
        let ext_confirm = self.has_ext_confirm();
        let grid = self.screen == Screen::Emoji || self.is_ext_grid();
        let search_shown = self.ext_shows_search();
        let tab_ring = matches!(self.screen, Screen::Launcher | Screen::Clipboard);

        enum Cmd {
            Escape,
            Menu,
            Up,
            Down,
            Left,
            Right,
            PageUp,
            PageDown,
            Tab(bool),
            BackspaceEmpty,
            Action(usize),
            Primary,
        }
        let mut cmds = Vec::new();
        if ext_confirm {
            let (accept, cancel) = ctx.input_mut(|i| (take(i, Chord::plain(Key::Enter)), take(i, Chord::plain(Key::Escape))));
            if accept || cancel {
                self.ext_confirm(accept);
            }
            return;
        }
        ctx.input_mut(|i| {
            if take(i, Chord::plain(Key::Escape)) {
                cmds.push(Cmd::Escape);
            }
            if take(i, Chord::ctrl(Key::K)) {
                cmds.push(Cmd::Menu);
            }
            if self.menu.is_some() {
                if take(i, Chord::plain(Key::ArrowUp)) {
                    cmds.push(Cmd::Up);
                }
                if take(i, Chord::plain(Key::ArrowDown)) {
                    cmds.push(Cmd::Down);
                }
                if take(i, Chord::plain(Key::Enter)) {
                    cmds.push(Cmd::Primary);
                }
                // Typing while the menu is open must not edit the query.
                i.events.retain(|e| !matches!(e, Event::Text(_) | Event::Key { .. } | Event::Paste(_)));
                return;
            }
            // Row chords: most specific first (Ctrl+Shift+Enter before Ctrl+Enter before Enter).
            let mut chords = row_actions.clone();
            chords.sort_by_key(|(_, c)| std::cmp::Reverse(c.ctrl as u8 + c.shift as u8 + c.alt as u8));
            if form {
                // Fields own the arrows, Tab and Backspace; Enter submits unless a text area has focus.
                for (index, chord) in chords {
                    if (chord.ctrl || chord.alt) && take(i, chord) {
                        cmds.push(Cmd::Action(index));
                    }
                }
                if !textarea && take(i, Chord::plain(Key::Enter)) {
                    cmds.push(Cmd::Primary);
                }
                return;
            }
            for chord in [Chord::plain(Key::ArrowUp), Chord::ctrl(Key::ArrowUp)] {
                while take(i, chord) {
                    cmds.push(Cmd::Up);
                }
            }
            for chord in [Chord::plain(Key::ArrowDown), Chord::ctrl(Key::ArrowDown)] {
                while take(i, chord) {
                    cmds.push(Cmd::Down);
                }
            }
            if take(i, Chord::plain(Key::PageUp)) {
                cmds.push(Cmd::PageUp);
            }
            if take(i, Chord::plain(Key::PageDown)) {
                cmds.push(Cmd::PageDown);
            }
            if tab_ring && take(i, Chord::plain(Key::Tab)) {
                cmds.push(Cmd::Tab(false));
            }
            if tab_ring && take(i, Chord::shift(Key::Tab)) {
                cmds.push(Cmd::Tab(true));
            }
            if (compact && query_empty) || grid {
                if take(i, Chord::plain(Key::ArrowLeft)) {
                    cmds.push(Cmd::Left);
                }
                if take(i, Chord::plain(Key::ArrowRight)) {
                    cmds.push(Cmd::Right);
                }
            }
            if query_empty && search_shown && self.screen != Screen::Launcher && take(i, Chord::plain(Key::Backspace)) {
                cmds.push(Cmd::BackspaceEmpty);
            }
            for (index, chord) in chords {
                if take(i, chord) {
                    cmds.push(Cmd::Action(index));
                }
            }
            if take(i, Chord::plain(Key::Enter)) {
                cmds.push(Cmd::Primary);
            }
        });

        for cmd in cmds {
            match cmd {
                Cmd::Escape => self.on_escape(),
                Cmd::Menu => {
                    self.menu = if self.menu.is_some() || menu_len == 0 { None } else { Some(0) };
                }
                Cmd::Up => match self.menu.as_mut() {
                    Some(m) => *m = m.saturating_sub(1),
                    None => self.move_selection(if grid { -2 } else { -1 }),
                },
                Cmd::Down => match self.menu.as_mut() {
                    Some(m) => *m = (*m + 1).min(menu_len.saturating_sub(1)),
                    None => {
                        if compact {
                            self.force_expanded = true;
                            self.rows_dirty = true;
                        } else {
                            self.move_selection(if grid { 2 } else { 1 });
                        }
                    }
                },
                Cmd::Left => {
                    if compact {
                        self.compact_selection = self.compact_selection.and_then(|s| s.checked_sub(1));
                    } else {
                        self.grid_horizontal = true;
                        self.move_selection(-1);
                        self.grid_horizontal = false;
                    }
                }
                Cmd::Right => {
                    if compact {
                        let n = self.compact_commands().len();
                        if n > 0 {
                            self.compact_selection = Some(self.compact_selection.map(|s| (s + 1).min(n - 1)).unwrap_or(0));
                        }
                    } else {
                        self.grid_horizontal = true;
                        self.move_selection(1);
                        self.grid_horizontal = false;
                    }
                }
                Cmd::PageUp => self.move_selection(-8),
                Cmd::PageDown => self.move_selection(8),
                Cmd::Tab(back) => {
                    let _ = back;
                    let next = if self.screen == Screen::Clipboard { Screen::Launcher } else { Screen::Clipboard };
                    self.enter_screen(next);
                }
                Cmd::BackspaceEmpty => {
                    if !self.ext_escape() {
                        self.enter_screen(Screen::Launcher);
                    }
                }
                Cmd::Action(index) => {
                    if compact && self.compact_selection.is_some() && index == 0 {
                        self.run_compact_selection();
                    } else {
                        self.activate(self.selection, index);
                    }
                }
                Cmd::Primary => {
                    if let Some(m) = self.menu {
                        self.activate(self.selection, m);
                    } else if compact && self.compact_selection.is_some() {
                        self.run_compact_selection();
                    } else if compact {
                        self.force_expanded = true;
                        self.rows_dirty = true;
                    } else {
                        self.activate(self.selection, 0);
                    }
                }
            }
        }
    }

    fn run_compact_selection(&mut self) {
        if let Some(command) = self.compact_selection.and_then(|s| self.compact_commands().get(s).copied()) {
            self.compact_selection = None;
            self.run_command(command, false);
        }
    }

    fn on_escape(&mut self) {
        if self.menu.is_some() {
            self.menu = None;
        } else if matches!(self.screen, Screen::Extension | Screen::ExtensionForm) && !(self.screen == Screen::Extension && !self.query.is_empty() && self.ext_shows_search()) {
            self.ext_escape();
        } else if self.screen == Screen::Extension && !self.query.is_empty() {
            self.query.clear();
            self.rows_dirty = true;
        } else if self.confirm.is_some() {
            self.confirm = None;
        } else if self.compact_selection.is_some() {
            self.compact_selection = None;
        } else if self.screen != Screen::Launcher {
            self.enter_screen(Screen::Launcher);
        } else if !self.query.is_empty() {
            // Clearing and collapsing are separate presses.
            self.query.clear();
            self.force_expanded = true;
            self.rows_dirty = true;
        } else if self.force_expanded && self.config.appearance.compact {
            self.force_expanded = false;
        } else {
            self.hide();
        }
    }

    // ---- Drawing ---------------------------------------------------------------------------

    pub(super) fn render(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.hover_armed = true;
        }
        self.handle_keys(&ctx);
        if !self.visible {
            return;
        }
        self.rebuild_rows_if_needed();
        let full = ui.max_rect();
        let painter = ui.painter().clone();
        let palette = self.palette;
        painter.rect_filled(full, CornerRadius::ZERO, palette.scrim);

        let compact = self.is_compact();
        let header = Rect::from_min_size(full.min, Vec2::new(full.width(), theme::COMPACT_HEIGHT));
        let mut clicks: Vec<Click> = Vec::new();
        self.render_header(ui, header, compact, &mut clicks);
        if !compact {
            let bar = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - theme::BOTTOM_BAR_HEIGHT), full.max);
            let body = Rect::from_min_max(Pos2::new(full.left(), header.bottom()), Pos2::new(full.right(), bar.top()));
            // A hairline under the header and over the bar keeps the floating bars legible.
            painter.hline(full.x_range(), header.bottom(), Stroke::new(1.0, palette.separator));
            painter.hline(full.x_range(), bar.top(), Stroke::new(1.0, palette.separator));
            if matches!(self.screen, Screen::Extension | Screen::ExtensionForm) {
                if self.ext_is_loading() {
                    self.render_loading_bar(&painter, header.bottom(), full.x_range());
                }
                self.render_extension_body(ui, body, &mut clicks);
            } else {
                self.render_body(ui, body, &mut clicks);
            }
            self.render_bottom_bar(ui, bar, &mut clicks);
            if self.menu.is_some() {
                self.render_menu(ui, bar, &mut clicks);
            }
            if self.has_ext_confirm() {
                self.render_confirm_overlay(ui, full);
            }
        }

        for click in clicks {
            match click {
                Click::Row(i) => {
                    self.selection = i;
                    self.activate(i, 0);
                }
                Click::Primary => self.activate(self.selection, 0),
                Click::ToggleMenu => {
                    let n = self.rows.get(self.selection).map(|r| r.actions.len()).unwrap_or(0);
                    self.menu = if self.menu.is_some() || n == 0 { None } else { Some(0) };
                }
                Click::MenuItem(i) => self.activate(self.selection, i),
                Click::Compact(i) => {
                    self.compact_selection = Some(i);
                    self.run_compact_selection();
                }
                Click::Back => {
                    if !self.ext_escape() {
                        self.enter_screen(Screen::Launcher);
                    }
                }
            }
        }
        if self.screen == Screen::Extension {
            self.ext_selection_changed();
        }
        self.scroll_to_selection = false;
    }

    /// Empty parts of the bars move the window, like a title bar (double-click resets the position).
    fn drag_area(&mut self, ui: &mut egui::Ui, rect: Rect, id: &str) {
        let resp = ui.interact(rect, egui::Id::new(id), Sense::click_and_drag());
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            self.reset_position();
        }
    }

    fn render_header(&mut self, ui: &mut egui::Ui, header: Rect, compact: bool, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        let painter = ui.painter().clone();
        // Registered first, so every control drawn on top of it keeps its own clicks.
        self.drag_area(ui, header, "drag-header");
        let icon_center = Pos2::new(header.left() + spacing::MD * 2.0 + 11.0, header.center().y);
        let is_root = self.screen == Screen::Launcher;
        let glyph = if is_root { '\u{E721}' } else { '\u{E72B}' };
        let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(26.0));
        let icon_resp = ui.interact(icon_rect, egui::Id::new("header-icon"), Sense::click());
        painter.text(icon_center, Align2::CENTER_CENTER, glyph.to_string(), fonts::icon_font(16.0), if icon_resp.hovered() && !is_root { palette.text_primary } else { palette.text_secondary });
        if icon_resp.clicked() && !is_root {
            clicks.push(Click::Back);
        }

        let mut right = header.right() - spacing::XL;
        if compact {
            let commands = self.compact_commands();
            let size = 34.0;
            for (index, command) in commands.iter().enumerate().rev() {
                let rect = Rect::from_center_size(Pos2::new(right - size / 2.0, header.center().y), Vec2::splat(size));
                let resp = ui.interact(rect, egui::Id::new(("compact", index)), Sense::click());
                let selected = self.compact_selection == Some(index);
                let fill = if selected {
                    theme::BRAND
                } else if resp.hovered() {
                    palette.selection
                } else {
                    palette.control_surface
                };
                painter.circle_filled(rect.center(), size / 2.0, fill);
                let (g, _) = command.glyph();
                painter.text(rect.center(), Align2::CENTER_CENTER, g.to_string(), fonts::icon_font(15.0), if selected { Color32::WHITE } else { palette.text_primary });
                if resp.clicked() {
                    clicks.push(Click::Compact(index));
                }
                resp.on_hover_text(tr(command.title_en()));
                right = rect.left() - spacing::SM;
            }
        } else if matches!(self.screen, Screen::Extension | Screen::ExtensionForm) {
            let before = right;
            right = self.render_ext_header_accessory(ui, header, right);
            // With a dropdown in the header, the title would only crowd the search field.
            if self.ext_shows_search() && right == before {
                let title = self.ext_title();
                let galley = elided(&painter, &title, FontId::proportional(12.5), palette.text_tertiary, 220.0);
                let pos = Pos2::new(right - galley.size().x, header.center().y - galley.size().y / 2.0);
                right = pos.x - spacing::LG;
                painter.galley(pos, galley, palette.text_tertiary);
            }
        } else if !is_root {
            let title = self.screen.title();
            let galley = painter.layout_no_wrap(title.to_string(), FontId::proportional(12.5), palette.text_tertiary);
            let pos = Pos2::new(right - galley.size().x, header.center().y - galley.size().y / 2.0);
            right = pos.x - spacing::LG;
            painter.galley(pos, galley, palette.text_tertiary);
        }
        if !self.ext_shows_search() {
            // Detail and Form screens have no search: the header carries the title instead.
            let field_left = header.left() + spacing::MD * 2.0 + 22.0 + spacing::XL;
            let title = self.ext_title();
            let galley = elided(&painter, &title, fonts::semibold(16.0), palette.text_primary, right - field_left);
            painter.galley(Pos2::new(field_left, header.center().y - galley.size().y / 2.0 - TEXT_LIFT), galley, palette.text_primary);
            return;
        }

        let field_left = header.left() + spacing::MD * 2.0 + 22.0 + spacing::XL;
        // Exactly one text row, centred on the same line as the search/back glyph.
        let row_height = painter.layout_no_wrap("Ág".into(), fonts::regular(theme::SEARCH_FONT_SIZE), palette.text_primary).size().y;
        let field = Rect::from_min_max(
            Pos2::new(field_left, header.center().y - row_height / 2.0 - TEXT_LIFT),
            Pos2::new(right - spacing::SM, header.center().y + row_height / 2.0 - TEXT_LIFT),
        );
        let placeholder = if self.screen == Screen::Extension { self.ext_placeholder() } else { self.screen.placeholder().to_string() };
        let hint = egui::RichText::new(placeholder).color(palette.text_tertiary).font(fonts::regular(theme::SEARCH_FONT_SIZE));
        let edit = egui::TextEdit::singleline(&mut self.query)
            .id(egui::Id::new("tinycast-search"))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(fonts::regular(theme::SEARCH_FONT_SIZE))
            .text_color(palette.text_primary)
            .hint_text(hint)
            .desired_width(field.width());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let response = child.add_sized(field.size(), edit);
        if self.menu.is_none() && (self.focus_field || !response.has_focus()) {
            response.request_focus();
            self.focus_field = false;
        }
        if response.changed() {
            self.rows_dirty = true;
            self.confirm = None;
            self.compact_selection = None;
            self.menu = None;
        }
    }

    fn render_body(&mut self, ui: &mut egui::Ui, body: Rect, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        if self.rows.is_empty() {
            let message = match self.screen {
                Screen::Clipboard if self.query.is_empty() => tr("Nothing copied yet"),
                Screen::Files if self.files.is_empty() && self.indexing_files => tr("Indexing files…"),
                Screen::Files if self.query.trim().is_empty() => tr("Type to search your files"),
                Screen::Windows if self.query.is_empty() => tr("No open windows"),
                _ => tr("No results"),
            };
            ui.painter().text(body.center(), Align2::CENTER_CENTER, message, FontId::proportional(14.0), palette.text_tertiary);
            return;
        }
        let preview_split = matches!(self.screen, Screen::Clipboard | Screen::Snippets);
        let list_rect = if preview_split {
            Rect::from_min_max(body.min, Pos2::new(body.left() + theme::CLIPBOARD_LIST_WIDTH, body.bottom()))
        } else {
            body
        };
        if self.screen == Screen::Emoji {
            self.render_emoji_grid(ui, body, clicks);
        } else {
            self.render_list(ui, list_rect, clicks);
        }
        if preview_split {
            let preview = Rect::from_min_max(Pos2::new(list_rect.right(), body.top()), body.max);
            ui.painter().vline(preview.left(), preview.y_range(), Stroke::new(1.0, palette.separator));
            self.render_preview(ui, preview.shrink2(Vec2::new(16.0, 12.0)));
        }
    }

    pub(super) fn render_list(&mut self, ui: &mut egui::Ui, rect: Rect, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let selection = self.selection;
        let scroll = self.scroll_to_selection;
        let hover_armed = self.hover_armed;
        let confirm = self.confirm.clone();
        let rows = &self.rows;
        let icons = &mut self.icons;
        egui::ScrollArea::vertical()
            .id_salt(("list", self.screen))
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(spacing::SM);
                let width = ui.available_width();
                for (index, row) in rows.iter().enumerate() {
                    if row.hidden {
                        continue;
                    }
                    if let Some(section) = &row.section {
                        let extra = if index == 0 { 0.0 } else { 8.0 };
                        let (r, _) = ui.allocate_exact_size(Vec2::new(width, theme::SECTION_HEADER_HEIGHT + extra), Sense::hover());
                        if ui.is_rect_visible(r) {
                            ui.painter().text(
                                Pos2::new(r.left() + spacing::MD * 2.0, r.bottom() - 7.0),
                                Align2::LEFT_BOTTOM,
                                section,
                                fonts::semibold(12.0),
                                palette.text_secondary,
                            );
                        }
                    }
                    let height = if row.calc.is_some() { CALC_ROW } else { theme::ROW_HEIGHT };
                    let (outer, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
                    if index == selection && scroll {
                        ui.scroll_to_rect(outer.expand2(Vec2::new(0.0, 30.0)), None);
                    }
                    if resp.clicked() {
                        clicks.push(Click::Row(index));
                    }
                    if !ui.is_rect_visible(outer) {
                        continue;
                    }
                    let r = outer.shrink2(Vec2::new(spacing::MD, 1.0));
                    let painter = ui.painter();
                    let selected = index == selection;
                    let hovered = hover_armed && resp.hovered();
                    if let Some(calc) = &row.calc {
                        paint_calc_card(painter, r.shrink2(Vec2::new(0.0, 3.0)), calc, selected, &palette);
                        continue;
                    }
                    if selected {
                        painter.rect_filled(r, radius::ROW, palette.selection);
                    } else if hovered {
                        painter.rect_filled(r, radius::ROW, palette.row_hover);
                    }
                    let confirming = confirm.as_ref().is_some_and(|(k, _)| *k == row.key);
                    paint_row(painter, r, row, icons, &palette, confirming);
                }
                ui.add_space(spacing::SM);
            });
    }

    fn render_emoji_grid(&mut self, ui: &mut egui::Ui, rect: Rect, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let selection = self.selection;
        let scroll = self.scroll_to_selection;
        let hover_armed = self.hover_armed;
        let rows = &self.rows;
        let icons = &mut self.icons;
        let mut grid = Vec::with_capacity(rows.len());
        egui::ScrollArea::vertical()
            .id_salt("emoji-grid")
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let width = ui.available_width() - spacing::MD * 2.0;
                let columns = ((width + EMOJI_GAP) / (EMOJI_CELL + EMOJI_GAP)).floor().max(1.0) as usize;
                let left = ui.min_rect().left() + spacing::MD + (width - (columns as f32 * (EMOJI_CELL + EMOJI_GAP) - EMOJI_GAP)) / 2.0;
                ui.add_space(spacing::SM);
                let mut visual_row = 0usize;
                let mut col = 0usize;
                let mut line_top = ui.cursor().top();
                let mut first = true;
                for (index, row) in rows.iter().enumerate() {
                    if let Some(section) = &row.section {
                        if !first {
                            ui.allocate_exact_size(Vec2::new(width, EMOJI_CELL + EMOJI_GAP), Sense::hover());
                            visual_row += 1;
                        }
                        col = 0;
                        let (r, _) = ui.allocate_exact_size(Vec2::new(width, theme::SECTION_HEADER_HEIGHT + if first { 0.0 } else { 6.0 }), Sense::hover());
                        ui.painter().text(Pos2::new(r.left() + spacing::MD, r.bottom() - 7.0), Align2::LEFT_BOTTOM, section, fonts::semibold(12.0), palette.text_secondary);
                        line_top = ui.cursor().top();
                    } else if col == columns {
                        ui.allocate_exact_size(Vec2::new(width, EMOJI_CELL + EMOJI_GAP), Sense::hover());
                        visual_row += 1;
                        col = 0;
                        line_top = ui.cursor().top();
                    }
                    first = false;
                    let cell = Rect::from_min_size(Pos2::new(left + col as f32 * (EMOJI_CELL + EMOJI_GAP), line_top), Vec2::splat(EMOJI_CELL));
                    grid.push((visual_row, col));
                    col += 1;
                    let resp = ui.interact(cell, egui::Id::new(("emoji", index)), Sense::click());
                    if index == selection && scroll {
                        ui.scroll_to_rect(cell.expand(24.0), None);
                    }
                    if resp.clicked() {
                        clicks.push(Click::Row(index));
                    }
                    if !ui.is_rect_visible(cell) {
                        continue;
                    }
                    let painter = ui.painter();
                    if index == selection {
                        painter.rect_filled(cell, radius::EMOJI_CELL, palette.selection);
                    } else if hover_armed && resp.hovered() {
                        painter.rect_filled(cell, radius::EMOJI_CELL, palette.row_hover);
                    }
                    icons::paint(painter, Rect::from_center_size(cell.center(), Vec2::splat(32.0)), &row.icon, icons, &palette);
                }
                ui.allocate_exact_size(Vec2::new(width, EMOJI_CELL + spacing::SM), Sense::hover());
            });
        self.grid = grid;
    }

    fn render_preview(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let palette = self.palette;
        let Some(preview) = self.rows.get(self.selection).and_then(|r| r.preview.clone()) else { return };
        let painter = ui.painter().clone();
        let meta_height = 74.0;
        let content = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - meta_height));
        let mut meta: Vec<(&str, String)> = Vec::new();
        match preview {
            Preview::Text(text) => {
                self.preview_text(ui, content, &text);
                meta.push((tr("Characters"), text.chars().count().to_string()));
                meta.push((tr("Words"), text.split_whitespace().count().to_string()));
            }
            Preview::File(path) => {
                meta.push((tr("Path"), path.display().to_string()));
            }
            Preview::Clip(id) => {
                let Some(entry) = self.clipboard.get(id).cloned() else { return };
                match entry.kind {
                    ClipKind::Text => {
                        if let Some(color) = entry.color() {
                            let swatch = Rect::from_min_size(content.min, Vec2::new(content.width(), 90.0));
                            painter.rect_filled(swatch, radius::CARD, color);
                            painter.rect_stroke(swatch, radius::CARD, Stroke::new(1.0, palette.card_stroke), StrokeKind::Inside);
                            let below = Rect::from_min_max(Pos2::new(content.left(), swatch.bottom() + 10.0), content.max);
                            self.preview_text(ui, below, &entry.text);
                        } else {
                            self.preview_text(ui, content, &entry.text);
                        }
                        meta.push((tr("Characters"), entry.text.chars().count().to_string()));
                        meta.push((tr("Words"), entry.text.split_whitespace().count().to_string()));
                    }
                    ClipKind::Image => {
                        if let Some(path) = &entry.image {
                            let key = icons::IconKey { spec: IconSpec::Thumbnail(path.clone()), px: 384 };
                            if let Some(texture) = self.icons.texture(&key) {
                                let size = texture.size_vec2();
                                let scale = (content.width() / size.x).min(content.height() / size.y).min(1.0 * painter.pixels_per_point().recip() * 2.0);
                                let fitted = Rect::from_center_size(content.center(), size * scale.max(0.05));
                                painter.image(texture.id(), fitted, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                            }
                        }
                        meta.push((tr("Dimensions"), format!("{} × {}", entry.width, entry.height)));
                    }
                    ClipKind::Files => {
                        let mut y = content.top();
                        for file in entry.files.iter().take(12) {
                            let row = Rect::from_min_size(Pos2::new(content.left(), y), Vec2::new(content.width(), 28.0));
                            icons::paint(&painter, Rect::from_min_size(row.min + Vec2::new(0.0, 3.0), Vec2::splat(22.0)), &IconSpec::Path(file.clone()), &mut self.icons, &palette);
                            let g = elided(&painter, &file.display().to_string(), FontId::proportional(13.0), palette.text_primary, row.width() - 30.0);
                            painter.galley(Pos2::new(row.left() + 30.0, row.center().y - g.size().y / 2.0), g, palette.text_primary);
                            y += 30.0;
                        }
                        meta.push((tr("Files"), entry.files.len().to_string()));
                    }
                }
                if let Some(source) = &entry.source {
                    meta.insert(0, (tr("Source"), source.trim_end_matches(".exe").to_string()));
                }
            }
        }
        // Metadata rows, upstream's info list under the preview.
        let mut y = rect.bottom() - meta.len().min(3) as f32 * 22.0;
        painter.hline(rect.x_range(), y - 8.0, Stroke::new(1.0, palette.separator));
        for (label, value) in meta.into_iter().take(3) {
            painter.text(Pos2::new(rect.left(), y + 9.0), Align2::LEFT_CENTER, label, FontId::proportional(12.0), palette.text_tertiary);
            let g = elided(&painter, &value, FontId::proportional(12.0), palette.text_secondary, rect.width() * 0.65);
            painter.galley(Pos2::new(rect.right() - g.size().x, y + 9.0 - g.size().y / 2.0), g, palette.text_secondary);
            y += 22.0;
        }
    }

    fn preview_text(&self, ui: &mut egui::Ui, rect: Rect, text: &str) {
        let palette = self.palette;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        egui::ScrollArea::vertical().id_salt(("preview", self.selection)).auto_shrink([false, false]).show(&mut child, |ui| {
            let shown: String = text.chars().take(20_000).collect();
            ui.add(egui::Label::new(egui::RichText::new(shown).font(FontId::proportional(13.5)).color(palette.text_primary)).wrap());
        });
    }

    fn render_bottom_bar(&mut self, ui: &mut egui::Ui, bar: Rect, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        let painter = ui.painter().clone();
        self.drag_area(ui, bar, "drag-bar");
        let cy = bar.center().y;
        let mut left = bar.left() + spacing::MD * 2.0;

        // Left: the toast, a pending confirmation, or Tinycast's mark.
        if let Some((_, _)) = &self.confirm {
            painter.text(Pos2::new(left, cy), Align2::LEFT_CENTER, '\u{E7BA}'.to_string(), fonts::icon_font(14.0), palette.destructive);
            left += 22.0;
            painter.text(Pos2::new(left, cy), Align2::LEFT_CENTER, tr("Press Enter again to confirm"), FontId::proportional(13.0), palette.destructive);
        } else if let Some(toast) = self.ext_toast().filter(|_| self.screen == Screen::Extension).cloned() {
            let (g, c) = match toast.style.as_str() {
                "failure" => ('\u{E7BA}', palette.destructive),
                "animated" => {
                    let t = painter.ctx().input(|i| i.time);
                    painter.ctx().request_repaint_after(std::time::Duration::from_millis(80));
                    (if (t * 3.0) as i64 % 2 == 0 { '\u{E895}' } else { '\u{E72C}' }, theme::BRAND)
                }
                _ => ('\u{E73E}', palette.success),
            };
            painter.text(Pos2::new(left, cy), Align2::LEFT_CENTER, g.to_string(), fonts::icon_font(14.0), c);
            left += 22.0;
            let text = match &toast.message {
                Some(m) if !m.is_empty() => format!("{}  ·  {m}", toast.title),
                _ => toast.title.clone(),
            };
            let galley = elided(&painter, &text, FontId::proportional(13.0), palette.text_primary, bar.width() * 0.5);
            painter.galley(Pos2::new(left, cy - galley.size().y / 2.0), galley, palette.text_primary);
        } else if let Some(toast) = &self.toast {
            let (g, c) = if toast.success { ('\u{E73E}', palette.success) } else { ('\u{E7BA}', palette.destructive) };
            painter.text(Pos2::new(left, cy), Align2::LEFT_CENTER, g.to_string(), fonts::icon_font(14.0), c);
            left += 22.0;
            let galley = elided(&painter, &toast.message, FontId::proportional(13.0), palette.text_primary, bar.width() * 0.55);
            painter.galley(Pos2::new(left, cy - galley.size().y / 2.0), galley, palette.text_primary);
        } else {
            painter.text(Pos2::new(left + 8.0, cy), Align2::CENTER_CENTER, super::brand::BOLT.to_string(), fonts::icon_font(15.0), theme::BRAND);
            left += 24.0;
            let label = match self.screen {
                Screen::Launcher => match &self.rates {
                    Some(snapshot) if self.rows.first().and_then(|r| r.calc.as_ref()).is_some_and(|c| c.is_currency) => {
                        crate::i18n::tr1("Exchange rates from {}", &snapshot.date)
                    }
                    _ => "Tinycast".to_string(),
                },
                Screen::Extension | Screen::ExtensionForm => self.ext_title(),
                screen => screen.title().to_string(),
            };
            painter.text(Pos2::new(left, cy), Align2::LEFT_CENTER, label, FontId::proportional(13.0), palette.text_secondary);
        }

        // Right: Actions (Ctrl K) and the primary action (Enter).
        let Some(row) = self.rows.get(self.selection) else { return };
        let mut right = bar.right() - spacing::XL;
        let actions_label = tr("Actions");
        let caps_left = keycaps(&painter, right, cy, &["Ctrl".into(), "K".into()], &palette, true);
        let label_galley = painter.layout_no_wrap(actions_label.to_string(), FontId::proportional(13.0), palette.text_secondary);
        let label_pos = Pos2::new(caps_left - spacing::SM - label_galley.size().x, cy - label_galley.size().y / 2.0);
        let actions_rect = Rect::from_min_max(Pos2::new(label_pos.x - 8.0, bar.top() + 8.0), Pos2::new(right + 4.0, bar.bottom() - 8.0));
        let resp = ui.interact(actions_rect, egui::Id::new("bar-actions"), Sense::click());
        if resp.hovered() || self.menu.is_some() {
            painter.rect_filled(actions_rect, 8.0, palette.row_hover);
        }
        painter.galley(label_pos, label_galley, palette.text_secondary);
        if resp.clicked() {
            clicks.push(Click::ToggleMenu);
        }
        right = actions_rect.left() - spacing::SM;
        if !row.actions.is_empty() {
            painter.vline(right, (cy - 9.0)..=(cy + 9.0), Stroke::new(1.0, palette.separator));
        }
        right -= spacing::SM;

        if let Some(primary) = row.actions.first() {
            let caps_left = keycaps(&painter, right - 4.0, cy, &["↵".into()], &palette, true);
            let color = if primary.destructive { palette.destructive } else { palette.text_primary };
            let galley = painter.layout_no_wrap(primary.label.clone(), FontId::proportional(13.0), color);
            let pos = Pos2::new(caps_left - spacing::SM - galley.size().x, cy - galley.size().y / 2.0);
            let primary_rect = Rect::from_min_max(Pos2::new(pos.x - 8.0, bar.top() + 8.0), Pos2::new(right, bar.bottom() - 8.0));
            let resp = ui.interact(primary_rect, egui::Id::new("bar-primary"), Sense::click());
            if resp.hovered() {
                painter.rect_filled(primary_rect, 8.0, palette.row_hover);
            }
            painter.galley(pos, galley, color);
            if resp.clicked() {
                clicks.push(Click::Primary);
            }
        }
    }

    fn render_menu(&mut self, ui: &mut egui::Ui, bar: Rect, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        let Some(row) = self.rows.get(self.selection) else { return };
        let selected = self.menu.unwrap_or(0);
        let height = row.actions.len() as f32 * MENU_ROW + 12.0;
        let rect = Rect::from_min_size(
            Pos2::new(bar.right() - theme::MENU_WIDTH - spacing::LG, bar.top() - height - spacing::XS),
            Vec2::new(theme::MENU_WIDTH, height),
        );
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("actions-menu"));
        let painter = ui.ctx().layer_painter(layer);
        let shadow = egui::epaint::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(90) };
        painter.add(shadow.as_shape(rect, radius::MENU_PANEL));
        painter.rect(rect, radius::MENU_PANEL, palette.menu_fill, Stroke::new(1.0, palette.border), StrokeKind::Inside);
        for (index, action) in row.actions.iter().enumerate() {
            let item = Rect::from_min_size(Pos2::new(rect.left() + 6.0, rect.top() + 6.0 + index as f32 * MENU_ROW), Vec2::new(rect.width() - 12.0, MENU_ROW));
            let resp = ui.interact(item, egui::Id::new(("menu-item", index)), Sense::click());
            if index == selected {
                painter.rect_filled(item, 8.0, palette.selection);
            } else if resp.hovered() {
                painter.rect_filled(item, 8.0, palette.row_hover);
            }
            let color = if action.destructive { palette.destructive } else { palette.text_primary };
            let caps = action.chord.map(|c| c.caps()).unwrap_or_default();
            let caps_left = if caps.is_empty() { item.right() } else { keycaps(&painter, item.right() - 6.0, item.center().y, &caps, &palette, false) };
            let g = elided(&painter, &action.label, FontId::proportional(13.0), color, caps_left - item.left() - 20.0);
            painter.galley(Pos2::new(item.left() + 10.0, item.center().y - g.size().y / 2.0), g, color);
            if resp.clicked() {
                clicks.push(Click::MenuItem(index));
            }
        }
        // A click outside the menu closes it.
        if ui.ctx().input(|i| i.pointer.any_click()) {
            if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                if !rect.contains(pos) && !Rect::from_min_max(Pos2::new(bar.right() - 160.0, bar.top()), bar.max).contains(pos) {
                    self.menu = None;
                }
            }
        }
    }

    pub(super) fn render_hud(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        let full = ui.max_rect();
        let painter = ui.painter();
        painter.rect_filled(full, CornerRadius::ZERO, palette.scrim);
        if let Some(toast) = &self.toast {
            let (g, c) = if toast.success { ('\u{E73E}', palette.success) } else { ('\u{E7BA}', palette.destructive) };
            let galley = elided(painter, &toast.message, FontId::proportional(14.0), palette.text_primary, full.width() - 70.0);
            let total = 24.0 + galley.size().x;
            let left = full.center().x - total / 2.0;
            painter.text(Pos2::new(left + 8.0, full.center().y), Align2::CENTER_CENTER, g.to_string(), fonts::icon_font(15.0), c);
            painter.galley(Pos2::new(left + 24.0, full.center().y - galley.size().y / 2.0), galley, palette.text_primary);
        }
    }
}

fn paint_row(painter: &egui::Painter, r: Rect, row: &Row, icons: &mut icons::IconCache, palette: &Palette, confirming: bool) {
    let icon_rect = Rect::from_center_size(Pos2::new(r.left() + spacing::MD + theme::ROW_ICON / 2.0, r.center().y), Vec2::splat(theme::ROW_ICON));
    icons::paint(painter, icon_rect, &row.icon, icons, palette);

    let mut right = r.right() - spacing::LG;
    if confirming {
        let g = painter.layout_no_wrap(tr("Press Enter again to confirm").to_string(), FontId::proportional(12.0), palette.destructive);
        right -= g.size().x;
        painter.galley(Pos2::new(right, r.center().y - g.size().y / 2.0), g, palette.destructive);
        right -= spacing::MD;
    } else if !row.accessories.is_empty() {
        for accessory in row.accessories.iter().rev() {
            let color = accessory.color.map(|[r, g, b]| Color32::from_rgb(r, g, b));
            if accessory.tag && !accessory.text.is_empty() {
                let c = color.unwrap_or(palette.text_secondary);
                let g = painter.layout_no_wrap(accessory.text.clone(), FontId::proportional(11.5), c);
                let pill = Rect::from_min_max(Pos2::new(right - g.size().x - 12.0, r.center().y - 10.0), Pos2::new(right, r.center().y + 10.0));
                painter.rect_filled(pill, 6.0, c.gamma_multiply(0.18));
                painter.galley(pill.center() - g.size() / 2.0, g, c);
                right = pill.left() - spacing::SM;
                continue;
            }
            if !accessory.text.is_empty() {
                let c = color.unwrap_or(palette.text_tertiary);
                let g = elided(painter, &accessory.text, FontId::proportional(12.0), c, 180.0);
                right -= g.size().x;
                painter.galley(Pos2::new(right, r.center().y - g.size().y / 2.0), g, c);
                right -= 4.0;
            }
            if !matches!(accessory.icon, IconSpec::None) {
                let icon = Rect::from_center_size(Pos2::new(right - 8.0, r.center().y), Vec2::splat(16.0));
                icons::paint(painter, icon, &accessory.icon, icons, palette);
                right = icon.left() - 4.0;
            }
            right -= spacing::SM;
        }
    } else if !row.accessory.is_empty() {
        let g = painter.layout_no_wrap(row.accessory.clone(), FontId::proportional(12.0), palette.text_tertiary);
        right -= g.size().x;
        painter.galley(Pos2::new(right, r.center().y - g.size().y / 2.0), g, palette.text_tertiary);
        right -= spacing::MD;
    }
    if !row.keycaps.is_empty() {
        right = keycaps(painter, right, r.center().y, &row.keycaps, palette, false) - spacing::SM;
    }
    if row.favorite {
        painter.text(Pos2::new(right - 6.0, r.center().y), Align2::CENTER_CENTER, '\u{E735}'.to_string(), fonts::icon_font(11.0), theme::BRAND);
        right -= 18.0;
    }
    let text_left = icon_rect.right() + spacing::LG;
    let available = (right - text_left).max(20.0);
    let title = elided(painter, &row.title, FontId::proportional(theme::BODY_FONT_SIZE), palette.text_primary, available);
    let title_w = title.size().x;
    painter.galley(Pos2::new(text_left, r.center().y - title.size().y / 2.0), title, palette.text_primary);
    if !row.subtitle.is_empty() && available - title_w > 40.0 {
        let sub = elided(painter, &row.subtitle, FontId::proportional(13.0), palette.text_secondary, available - title_w - spacing::MD);
        painter.galley(Pos2::new(text_left + title_w + spacing::MD, r.center().y - sub.size().y / 2.0 + 0.5), sub, palette.text_secondary);
    }
}

fn paint_calc_card(painter: &egui::Painter, r: Rect, calc: &crate::features::calculator::CalcResult, selected: bool, palette: &Palette) {
    let fill = if selected { palette.selection } else { palette.card_fill };
    painter.rect(r, radius::CARD, fill, Stroke::new(1.0, palette.card_stroke), StrokeKind::Inside);
    let half = r.width() / 2.0;
    let left = Rect::from_min_size(r.min, Vec2::new(half, r.height()));
    let right = Rect::from_min_max(Pos2::new(r.left() + half, r.top()), r.max);
    painter.vline(r.center().x, (r.top() + 14.0)..=(r.bottom() - 14.0), Stroke::new(1.0, palette.card_stroke));
    painter.circle(r.center(), 13.0, palette.scrim, Stroke::new(1.0, palette.card_stroke));
    painter.text(r.center(), Align2::CENTER_CENTER, '\u{E72A}'.to_string(), fonts::icon_font(11.0), palette.text_secondary);

    let column = |rect: Rect, text: &str, label: &Option<String>, size: f32, color: Color32| {
        let g = elided(painter, text, fonts::semibold(size), color, rect.width() - 50.0);
        let has_label = label.is_some();
        let y = if has_label { rect.center().y - 9.0 } else { rect.center().y };
        painter.galley(Pos2::new(rect.center().x - g.size().x / 2.0, y - g.size().y / 2.0), g, color);
        if let Some(label) = label {
            let lg = painter.layout_no_wrap(label.clone(), FontId::proportional(11.5), palette.text_secondary);
            let pill = Rect::from_center_size(Pos2::new(rect.center().x, rect.center().y + 19.0), lg.size() + Vec2::new(14.0, 6.0));
            painter.rect_filled(pill, pill.height() / 2.0, palette.control_surface);
            painter.galley(pill.center() - lg.size() / 2.0, lg, palette.text_secondary);
        }
    };
    let source = calc.source_label.as_deref().map(crate::i18n::tr_owned);
    let target = calc.target_label.as_deref().map(crate::i18n::tr_owned);
    column(left, &calc.expression, &source, 17.0, palette.text_secondary);
    if calc.is_error {
        let g = elided(painter, &calc.display, FontId::proportional(13.5), palette.text_tertiary, right.width() - 40.0);
        painter.galley(right.center() - g.size() / 2.0, g, palette.text_tertiary);
    } else {
        column(right, &calc.display, &target, 22.0, palette.text_primary);
    }
}
