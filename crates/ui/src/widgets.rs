//! The parts every screen is built from. Fields sink (darker than the panel, with a border);
//! buttons rise (lighter, no border); amber marks the one main action and the selection.

use crate::icons::{self, Icon};
use crate::theme;
use backline_devices::{ParamInfo, Unit};
use egui::AsIdSalt;
use egui::{
    Align2, Color32, CursorIcon, FontId, Frame, Margin, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke,
    StrokeKind, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use std::f32::consts::PI;
use std::ops::RangeInclusive;

/// A panel on the ground.
pub fn panel() -> Frame {
    Frame::new().fill(theme::panel()).stroke(Stroke::new(1.0, theme::edge())).corner_radius(14).inner_margin(16)
}

/// A card inside a panel.
pub fn card() -> Frame {
    Frame::new().fill(theme::card()).corner_radius(12).inner_margin(12)
}

/// Runs `add` in a child ui laid out top-down inside `rect`. The parent's layout does not move:
/// `rect` is already part of something allocated.
pub fn region<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    add(&mut child)
}

/// A pinch: how much it zooms, around where, and how far its fingers moved together.
pub struct Pinch {
    pub zoom: f32,
    pub at: egui::Pos2,
    pub pan: egui::Vec2,
}

/// A pinch on `rect`: fingers that came down on it, or else a trackpad pinch or Ctrl+wheel with the
/// pointer on it (`hovered`).
pub fn pinch(ui: &Ui, rect: Rect, hovered: bool) -> Option<Pinch> {
    if let Some(m) = ui.ctx().multi_touch() {
        return rect.contains(m.start_pos).then_some(Pinch {
            zoom: m.zoom_delta,
            at: m.center_pos,
            pan: m.translation_delta,
        });
    }
    let (zoom, at) = ui.input(|i| (i.zoom_delta(), i.pointer.hover_pos()));
    (hovered && (zoom - 1.0).abs() > 1e-3).then_some(Pinch { zoom, at: at?, pan: egui::Vec2::ZERO })
}

/// Whether the window lays out for fingers.
pub fn touch(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::unique("touch"))).unwrap_or(false)
}

pub fn set_touch(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("touch"), on));
}

/// A control's height: nothing tappable under 44.
fn target(ui: &Ui, height: f32) -> f32 {
    if touch(ui.ctx()) { height.max(44.0) } else { height }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Amber: the one main action.
    Primary,
    /// Rises above the panel.
    Secondary,
    /// Rises above a card.
    Raised,
    /// No fill until hovered.
    Ghost,
}

/// A button with an optional icon.
pub fn button(ui: &mut Ui, look: Look, icon: Option<Icon>, text: &str, height: f32) -> Response {
    let height = target(ui, height);
    let (size, weight) = if look == Look::Primary { (14.0, 650.0) } else { (13.5, 600.0) };
    let g = theme::galley(ui.painter(), text, size, weight, f32::INFINITY);
    let pad = if icon.is_some() { 10.0 } else { 14.0 };
    let icon_w = if icon.is_some() { 23.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(pad * 2.0 + icon_w + g.size().x, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.has_focus();
        let (fill, fg) = match look {
            Look::Primary => (if hot { theme::accent_hover() } else { theme::accent() }, theme::on_accent()),
            Look::Secondary => (if hot { theme::raised_hover() } else { theme::raised() }, theme::text1()),
            Look::Raised => (if hot { theme::field_hover() } else { theme::raised_hover() }, theme::text1()),
            Look::Ghost => (
                if hot { theme::ghost_hover() } else { Color32::TRANSPARENT },
                if hot { theme::text1() } else { theme::text2() },
            ),
        };
        let p = ui.painter();
        p.rect_filled(rect, 8.0, fill);
        let mut x = rect.left() + pad;
        if let Some(icon) = icon {
            icons::paint(p, Rect::from_min_size(pos2(x, rect.center().y - 8.0), Vec2::splat(16.0)), icon, fg);
            x += icon_w;
        }
        p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, fg);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), text));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn primary(ui: &mut Ui, icon: Option<Icon>, text: &str) -> Response {
    button(ui, Look::Primary, icon, text, 36.0)
}

pub fn secondary(ui: &mut Ui, icon: Option<Icon>, text: &str) -> Response {
    button(ui, Look::Secondary, icon, text, 32.0)
}

pub fn ghost(ui: &mut Ui, icon: Option<Icon>, text: &str) -> Response {
    button(ui, Look::Ghost, icon, text, 30.0)
}

/// A square ghost button with an icon; `tip` names it.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    icon_button_sized(ui, icon, tip, 30.0, theme::text2())
}

pub fn icon_button_sized(ui: &mut Ui, icon: Icon, tip: &str, size: f32, color: Color32) -> Response {
    let size = target(ui, size);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.has_focus();
        let p = ui.painter();
        p.rect_filled(rect, 7.0, if hot { theme::ghost_hover() } else { Color32::TRANSPARENT });
        let s = (size * 0.55).round();
        icons::paint(
            p,
            Rect::from_center_size(rect.center(), Vec2::splat(s)),
            icon,
            if hot { theme::text1() } else { color },
        );
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), tip));
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

/// A field showing `text` that opens a menu; `items` fills the menu.
pub fn select<R>(
    ui: &mut Ui,
    id: impl AsIdSalt,
    text: &str,
    width: f32,
    items: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let height = target(ui, 34.0);
    select_h(ui, id, text, width, height, items)
}

pub fn select_h<R>(
    ui: &mut Ui,
    id: impl AsIdSalt,
    text: &str,
    width: f32,
    height: f32,
    items: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let resp = ui.interact(rect, ui.make_persistent_id(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if ui.is_rect_visible(rect) {
        let border = if open {
            theme::accent()
        } else if resp.hovered() {
            theme::field_hover()
        } else {
            theme::line()
        };
        let p = ui.painter();
        p.rect(rect, 8.0, theme::field(), Stroke::new(1.0, border), StrokeKind::Inside);
        let size = if height < 32.0 { 13.0 } else { 14.0 };
        theme::text_max(
            p,
            pos2(rect.left() + 11.0, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            size,
            400.0,
            theme::text1(),
            rect.width() - 38.0,
        );
        let chevron = Rect::from_center_size(pos2(rect.right() - 15.0, rect.center().y), Vec2::splat(15.0));
        icons::paint(p, chevron, if open { Icon::Up } else { Icon::Down }, theme::text3());
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, ui.is_enabled(), text));
    egui::Popup::menu(&resp).width(width.max(180.0)).show(items).map(|r| r.inner)
}

/// A title that opens a menu: attach one with `egui::Popup::menu`.
pub fn title_button(ui: &mut Ui, text: &str, size: f32, width: f32) -> Response {
    let g = theme::galley_w(ui.painter(), text, size, 700.0, 92.0, width);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 42.0, (size * 1.8).round()), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 8.0, theme::ghost_hover());
    }
    p.galley(pos2(rect.left() + 6.0, rect.center().y - g.size().y / 2.0), g, theme::text1());
    let chevron = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), Vec2::splat(18.0));
    icons::paint(p, chevron, Icon::Down, theme::text3());
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, ui.is_enabled(), text));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A menu of actions behind a three-dot button.
pub fn more<R>(ui: &mut Ui, tip: &str, items: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let resp = icon_button(ui, Icon::More, tip);
    egui::Popup::menu(&resp).width(200.0).show(items).map(|r| r.inner)
}

/// A menu item; the selected one shows a check.
pub fn item(ui: &mut Ui, selected: bool, text: &str) -> Response {
    item_full(ui, selected, None, text, None, theme::text1())
}

/// A menu item with a second line.
pub fn item_detail(ui: &mut Ui, selected: bool, text: &str, detail: &str) -> Response {
    item_full(ui, selected, None, text, Some(detail), theme::text1())
}

/// A menu action with an icon.
pub fn action(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    item_full(ui, false, Some(icon), text, None, theme::text1())
}

/// A menu action that deletes something.
pub fn danger(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    item_full(ui, false, Some(icon), text, None, theme::problem_text())
}

/// A menu action with its keyboard shortcut on the right.
pub fn action_key(ui: &mut Ui, icon: Icon, text: &str, key: &str, danger: bool) -> Response {
    let color = if danger { theme::problem_text() } else { theme::text1() };
    let r = item_full(ui, false, Some(icon), text, None, color);
    let at = pos2(r.rect.right() - 10.0, r.rect.center().y);
    kbd(ui.painter(), at, Align2::RIGHT_CENTER, key);
    r
}

/// A key name on a small outlined chip ("Del", "F2"); returns its rect.
pub fn kbd(p: &Painter, at: Pos2, anchor: Align2, key: &str) -> Rect {
    let g = theme::galley(p, key, 11.0, 500.0, 120.0);
    let rect = anchor.anchor_size(at, vec2(g.size().x + 10.0, 18.0));
    p.rect_stroke(rect, 5.0, Stroke::new(1.0, theme::line()), StrokeKind::Inside);
    p.galley(rect.center() - g.size() / 2.0, g, theme::text3());
    rect
}

/// The platform's name for the command key plus `key`: "⌘D" or "Ctrl+D".
pub fn cmd(key: &str) -> String {
    if cfg!(target_os = "macos") { format!("⌘{key}") } else { format!("Ctrl+{key}") }
}

fn item_full(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Icon>,
    text: &str,
    detail: Option<&str>,
    color: Color32,
) -> Response {
    let height = if detail.is_some() { 42.0 } else { 32.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if selected {
            theme::menu_selected()
        } else if resp.hovered() {
            theme::menu_hover()
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(rect, 7.0, bg);
        let mut x = rect.left() + 10.0;
        if let Some(icon) = icon {
            icons::paint(p, Rect::from_min_size(pos2(x, rect.center().y - 8.0), Vec2::splat(16.0)), icon, color);
            x += 26.0;
        }
        let max = rect.right() - x - if selected { 30.0 } else { 8.0 };
        let weight = if selected { 600.0 } else { 400.0 };
        match detail {
            Some(d) => {
                theme::text_max(p, pos2(x, rect.top() + 6.0), Align2::LEFT_TOP, text, 13.5, weight, color, max);
                theme::text_max(
                    p,
                    pos2(x, rect.bottom() - 6.0),
                    Align2::LEFT_BOTTOM,
                    d,
                    11.5,
                    400.0,
                    theme::text2(),
                    max,
                );
            }
            None => {
                _ = theme::text_max(p, pos2(x, rect.center().y), Align2::LEFT_CENTER, text, 13.5, weight, color, max)
            }
        }
        if selected {
            let check = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), Vec2::splat(16.0));
            icons::paint(p, check, Icon::Check, theme::accent());
        }
    }
    resp.widget_info(|| WidgetInfo::selected(Role::MenuItem, ui.is_enabled(), selected, text));
    resp
}

/// A select over `(value, label)` options; true when the user picked another one.
pub fn choose<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: impl AsIdSalt,
    value: &mut T,
    options: &[(T, String)],
    width: f32,
) -> bool {
    let text = options.iter().find(|(v, _)| v == value).map_or("—", |(_, l)| l.as_str()).to_string();
    let mut picked = None;
    select(ui, id, &text, width, |ui| {
        for (v, label) in options {
            if item(ui, v == value, label).clicked() {
                picked = Some(v.clone());
            }
        }
    });
    match picked {
        Some(v) if v != *value => {
            *value = v;
            true
        }
        _ => false,
    }
}

/// [`choose`] over names; a value that is not an option still shows.
pub fn combo(ui: &mut Ui, id: impl AsIdSalt, value: &mut String, options: &[String], width: f32) -> bool {
    let mut opts: Vec<(String, String)> = options.iter().map(|o| (o.clone(), o.clone())).collect();
    if !options.contains(value) {
        opts.insert(0, (value.clone(), value.clone()));
    }
    choose(ui, id, value, &opts, width)
}

/// The keyboard of a dialog's two buttons, Cancel and a red confirm: left and right (or Tab and
/// Shift+Tab) move between them, Enter presses the one in focus; it starts on confirm. Read it
/// first thing in the dialog, then draw [`Confirm::buttons`].
pub struct Confirm {
    id: egui::Id,
    on_confirm: bool,
    enter: bool,
}

impl Confirm {
    /// `subject`: what the dialog asks about (each one starts on confirm).
    pub fn read(ui: &mut Ui, subject: &str) -> Self {
        let id = egui::Id::unique(("confirm", subject));
        let mut on_confirm = ui.data(|d| d.get_temp(id)).unwrap_or(true);
        let mut enter = false;
        if !ui.ctx().any_popup_open() {
            // The two buttons have the keys: no other widget keeps egui's focus.
            if let Some(f) = ui.memory(|m| m.focused()) {
                ui.memory_mut(|m| m.surrender_focus(f));
            }
            let moves = ui.input_mut(|i| {
                [
                    (egui::Modifiers::NONE, egui::Key::ArrowLeft),
                    (egui::Modifiers::NONE, egui::Key::ArrowRight),
                    (egui::Modifiers::NONE, egui::Key::Tab),
                    (egui::Modifiers::SHIFT, egui::Key::Tab),
                ]
                .into_iter()
                .filter(|(m, k)| i.consume_key(*m, *k))
                .count()
            });
            on_confirm ^= moves % 2 == 1;
            enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        }
        ui.data_mut(|d| d.insert_temp(id, on_confirm));
        Self { id, on_confirm, enter }
    }

    /// Cancel and `danger`, right-aligned. Returns `true` to go ahead, `false` to cancel.
    pub fn buttons(self, ui: &mut Ui, danger: &str) -> Option<bool> {
        self.buttons_as(ui, danger, true)
    }

    /// Cancel and `yes`, red when `red`.
    pub fn buttons_as(self, ui: &mut Ui, yes: &str, red: bool) -> Option<bool> {
        let mut out = self.enter.then_some(self.on_confirm);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if dialog_button(ui, yes, red, self.on_confirm).clicked() {
                out = Some(true);
            }
            if dialog_button(ui, "Cancel", false, !self.on_confirm).clicked() {
                out = Some(false);
            }
        });
        if out.is_some() {
            ui.data_mut(|d| d.remove::<bool>(self.id));
        }
        out
    }
}

/// A dialog button; `focused` draws the ring that Enter presses.
fn dialog_button(ui: &mut Ui, text: &str, danger: bool, focused: bool) -> Response {
    let g = theme::galley(ui.painter(), text, 13.5, 650.0, 160.0);
    // Clicks only: the dialog moves the focus itself.
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 32.0), Sense::CLICK);
    let hot = resp.hovered();
    let (fill, color) = match (danger, hot) {
        (true, false) => (theme::problem_fill(), theme::problem_light()),
        (true, true) => (theme::problem_edge(), theme::problem_light()),
        (false, false) => (theme::raised(), theme::text1()),
        (false, true) => (theme::raised_hover(), theme::text1()),
    };
    let p = ui.painter();
    p.rect_filled(rect, 8.0, fill);
    p.galley(rect.center() - g.size() / 2.0, g, color);
    if focused {
        p.rect_stroke(rect.expand(3.0), 10.0, Stroke::new(2.0, theme::accent()), StrokeKind::Inside);
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, focused, text));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A one-line text field.
pub fn text_field(ui: &mut Ui, text: &mut String, width: f32, hint: &str) -> Response {
    let id = ui.next_auto_id();
    let focused = ui.memory(|m| m.has_focus(id));
    let frame = Frame::new()
        .fill(theme::field())
        .stroke(Stroke::new(1.0, if focused { theme::accent() } else { theme::line() }))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 8));
    ui.add(
        TextEdit::singleline(text)
            .id(id)
            .frame(frame)
            .hint_text(hint)
            .font(FontId::proportional(14.0))
            .desired_width(width - 22.0),
    )
}

/// A name that reads as text and edits in place.
pub fn inline_field(ui: &mut Ui, text: &mut String, width: f32) -> Response {
    let id = ui.next_auto_id();
    let focused = ui.memory(|m| m.has_focus(id));
    let frame = if focused {
        Frame::new().fill(theme::field()).stroke(Stroke::new(1.0, theme::accent())).corner_radius(6)
    } else {
        Frame::new().stroke(Stroke::new(1.0, Color32::TRANSPARENT))
    }
    .inner_margin(Margin::symmetric(4, 3));
    ui.add(TextEdit::singleline(text).id(id).frame(frame).font(theme::semibold(14.0)).desired_width(width))
        .on_hover_cursor(CursorIcon::Text)
}

fn rename_id(salt: &str) -> egui::Id {
    egui::Id::unique(("rename", salt))
}

/// A rename in progress: what is typed, whether the field had focus yet, and the name it renames.
#[derive(Clone)]
struct Renaming {
    buf: String,
    started: bool,
    of: String,
}

/// Turns the [`editable_title`] named `salt` into a field (from a menu, say).
/// Selects all of text field `id`'s `text`, so typing replaces it.
pub fn select_all(ctx: &egui::Context, id: egui::Id, text: &str) {
    if let Some(mut state) = TextEdit::load_state(ctx, id) {
        let all =
            egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
        state.cursor.set_char_range(Some(all));
        state.store(ctx, id);
    }
}

pub fn start_rename(ctx: &egui::Context, salt: &str, name: &str) {
    let state = Renaming { buf: name.to_string(), started: false, of: name.to_string() };
    ctx.data_mut(|d| d.insert_temp(rename_id(salt), state));
}

pub fn renaming(ctx: &egui::Context, salt: &str) -> bool {
    ctx.data(|d| d.get_temp::<Renaming>(rename_id(salt))).is_some()
}

/// A title with a pencil that turns it into a field. Returns the new name once the user
/// commits a valid change (Enter or clicking away; Esc cancels).
pub fn editable_title(ui: &mut Ui, salt: &str, name: &str, size: f32) -> Option<String> {
    match title_field(ui, salt, name, size) {
        Some(out) => out,
        None => {
            ui.label(theme::tw(name, size, 700.0, 92.0));
            if icon_button_sized(ui, Icon::Pencil, "Rename", 28.0, theme::text3()).clicked() {
                start_rename(ui.ctx(), salt, name);
            }
            None
        }
    }
}

/// While `name` is being renamed ([`start_rename`]), its field: `Some` of the new name once the
/// user commits a valid change. `None`: not renaming.
pub fn title_field(ui: &mut Ui, salt: &str, name: &str, size: f32) -> Option<Option<String>> {
    let id = rename_id(salt);
    // A rename of something else (the selection changed meanwhile) is dropped.
    let editing = ui.data(|d| d.get_temp::<Renaming>(id)).filter(|r| r.of == name);
    let mut out = None;
    match editing {
        None => {
            ui.data_mut(|d| d.remove::<Renaming>(id));
            return None;
        }
        Some(mut state) => {
            let focused = Frame::new()
                .fill(theme::field())
                .stroke(Stroke::new(1.0, theme::accent()))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(8, 4));
            let field =
                TextEdit::singleline(&mut state.buf).frame(focused).font(theme::semibold(size)).desired_width(280.0);
            let r = ui.add(field);
            if !state.started {
                r.request_focus();
                select_all(ui.ctx(), r.id, &state.buf);
            }
            if state.started && !r.has_focus() {
                ui.data_mut(|d| d.remove::<Renaming>(id));
                let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                let new = state.buf.trim();
                if !cancel && new != name && backline_model::valid_name(new) {
                    out = Some(new.to_string());
                }
            } else {
                state.started = true;
                ui.data_mut(|d| d.insert_temp(id, state));
            }
        }
    }
    Some(out)
}

/// An on/off switch.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let size = if touch(ui.ctx()) { vec2(46.0, 28.0) } else { vec2(36.0, 22.0) };
    switch_sized(ui, on, label, size)
}

pub fn switch_small(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    switch_sized(ui, on, label, vec2(30.0, 18.0))
}

fn switch_sized(ui: &mut Ui, on: &mut bool, label: &str, size: Vec2) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, size.y / 2.0, if *on { theme::accent() } else { theme::raised_hover() });
        let r = size.y / 2.0 - if size.y > 20.0 { 3.0 } else { 2.0 };
        let inset = size.y / 2.0;
        let x = if *on { rect.right() - inset } else { rect.left() + inset };
        p.circle_filled(pos2(x, rect.center().y), r, if *on { theme::on_accent() } else { theme::text2() });
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, ui.is_enabled(), *on, label));
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label)
}

/// One choice out of a few, side by side.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], width: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, theme::field());
    let inner = rect.shrink(3.0);
    let n = options.len().max(1) as f32;
    let w = (inner.width() - 2.0 * (n - 1.0)) / n;
    let mut changed = false;
    for (i, (v, label)) in options.iter().enumerate() {
        let r = Rect::from_min_size(inner.min + vec2(i as f32 * (w + 2.0), 0.0), vec2(w, inner.height()));
        let seg = ui.interact(r, resp.id.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = *v == *value;
        if seg.clicked() && !on {
            *value = *v;
            changed = true;
        }
        let p = ui.painter();
        if on {
            p.rect_filled(r, 7.0, theme::hover());
        }
        let color = if on || seg.hovered() { theme::text1() } else { theme::text2() };
        let weight = if on { 650.0 } else { 600.0 };
        theme::text_max(p, r.center(), Align2::CENTER_CENTER, label, 12.5, weight, color, w - 6.0);
        seg.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *label));
    }
    changed
}

/// What a [`stepper`] gave this frame.
pub enum Step {
    Same,
    By(i32),
    /// What was typed, confirmed.
    Typed(String),
}

/// What a [`stepper`] holds while it is typed in.
#[derive(Clone, Default)]
struct Typing {
    buf: String,
    /// What it showed when typing began.
    value: String,
    /// The last frame it was drawn.
    frame: u64,
    focused: bool,
}

/// `text` between − and + buttons. A click on it types: it starts as `start`, all selected; Enter
/// or a click away confirms, Esc cancels.
pub fn stepper(ui: &mut Ui, text: &str, start: &str, width: f32) -> Step {
    let height = target(ui, 32.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter().clone();
    p.rect(rect, 8.0, theme::field(), Stroke::new(1.0, theme::line()), StrokeKind::Inside);
    let mut out = Step::Same;
    let step = (height - 4.0).max(28.0);
    for (sign, icon, r) in [
        (-1, Icon::Minus, Rect::from_min_size(rect.min, vec2(step, height))),
        (1, Icon::Plus, Rect::from_min_size(pos2(rect.right() - step, rect.top()), vec2(step, height))),
    ] {
        let tip = if sign < 0 { "Less" } else { "More" };
        let b = ui.interact(r, resp.id.with(sign), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        if b.hovered() {
            p.rect_filled(r.shrink(2.0), 6.0, theme::ghost_hover());
        }
        icons::paint(&p, Rect::from_center_size(r.center(), Vec2::splat(13.0)), icon, theme::text2());
        b.widget_info(|| WidgetInfo::labeled(Role::Button, true, tip));
        if b.clicked() {
            out = Step::By(sign);
        }
    }
    let id = resp.id.with("typing");
    let frame = ui.ctx().cumulative_frame_nr();
    let held = ui.data(|d| d.get_temp::<Typing>(id));
    // A field that went away, or now shows another value, drops what was typed.
    let typing = held.filter(|t| t.value == text && t.frame + 1 >= frame);
    let middle = rect.shrink2(vec2(step, 0.0));
    if let Some(mut t) = typing {
        let field = TextEdit::singleline(&mut t.buf)
            .id(id)
            .frame(Frame::NONE)
            .font(FontId::proportional(13.0))
            .align(Align2::CENTER_CENTER)
            .desired_width(middle.width());
        let r = ui.put(middle, field);
        if !t.focused {
            r.request_focus();
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let end = egui::text::CCursor::new(t.buf.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            state.store(ui.ctx(), id);
        }
        if t.focused && !r.has_focus() {
            ui.data_mut(|d| d.remove_temp::<Typing>(id));
            if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                out = Step::Typed(t.buf);
            }
        } else {
            (t.focused, t.frame) = (true, frame);
            ui.data_mut(|d| d.insert_temp(id, t));
            ui.ctx().request_repaint();
        }
    } else {
        theme::text_max(&p, rect.center(), Align2::CENTER_CENTER, text, 13.0, 400.0, theme::text1(), width - 60.0);
        let zone = ui.interact(middle, id.with("zone"), Sense::click()).on_hover_cursor(CursorIcon::Text);
        zone.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
        if zone.clicked() {
            let typing = Typing { buf: start.to_string(), value: text.to_string(), frame, focused: false };
            ui.data_mut(|d| d.insert_temp(id, typing));
            ui.ctx().request_repaint();
        }
    }
    out
}

/// The number `text` starts with: "120 bpm", "-3", "1,5".
fn read_number(text: &str) -> Option<f64> {
    let t = text.trim().replace(',', ".").replace('−', "-");
    let end = t.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && "+-".contains(*c))));
    t.get(..end.map_or(t.len(), |e| e.0))?.parse().ok()
}

/// A number box: − and + move `value` by `step`, a click types it. `text`: how it reads. Returns
/// whether it changed.
pub fn number(ui: &mut Ui, value: &mut f64, step: f64, range: RangeInclusive<f64>, text: &str, width: f32) -> bool {
    let start = ((*value * 100.0).round() / 100.0).to_string();
    let to = match stepper(ui, text, &start, width) {
        Step::Same => return false,
        Step::By(d) => *value + f64::from(d) * step,
        Step::Typed(t) => match read_number(&t) {
            Some(x) => x,
            None => return false,
        },
    };
    let to = to.clamp(*range.start(), *range.end());
    let changed = to != *value;
    *value = to;
    changed
}

/// [`number`] for whole numbers: returns the new value.
pub fn whole(ui: &mut Ui, value: i32, step: i32, range: RangeInclusive<i32>, text: &str, width: f32) -> i32 {
    let mut x = f64::from(value);
    let (low, high) = (f64::from(*range.start()), f64::from(*range.end()));
    number(ui, &mut x, f64::from(step), low..=high, text, width);
    x.round() as i32
}

/// A number box of a MIDI note: types "C3", "F#2" or a number.
pub fn note_box(ui: &mut Ui, note: u8, range: RangeInclusive<u8>, width: f32) -> u8 {
    let to = match stepper(ui, &note_name(note), &note_name(note), width) {
        Step::Same => return note,
        Step::By(d) => i32::from(note) + d,
        Step::Typed(t) => match note_number(&t) {
            Some(n) => n,
            None => return note,
        },
    };
    to.clamp(i32::from(*range.start()), i32::from(*range.end())) as u8
}

/// The note `text` names, the way [`note_name`] writes it, or by number.
fn note_number(text: &str) -> Option<i32> {
    let t = text.trim().to_uppercase();
    if let Ok(n) = t.parse() {
        return Some(n);
    }
    let mut chars = t.chars();
    let base = match chars.next()? {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    let (sharp, octave) = rest.strip_prefix('#').map_or((0, rest), |r| (1, r));
    Some(base + sharp + (octave.replace('−', "-").parse::<i32>().ok()? + 2).checked_mul(12)?)
}

fn track(p: &Painter, rect: Rect, from: f32, to: f32) {
    let y = rect.center().y;
    let x = |t: f32| rect.left() + 6.0 + t.clamp(0.0, 1.0) * (rect.width() - 12.0);
    p.rect_filled(
        Rect::from_min_max(pos2(rect.left() + 6.0, y - 2.0), pos2(rect.right() - 6.0, y + 2.0)),
        2.0,
        theme::field(),
    );
    let (a, b) = (x(from.min(to)), x(from.max(to)));
    p.rect_filled(Rect::from_min_max(pos2(a, y - 2.0), pos2(b, y + 2.0)), 2.0, theme::value());
}

fn thumb(p: &Painter, rect: Rect, t: f32) {
    let x = rect.left() + 6.0 + t.clamp(0.0, 1.0) * (rect.width() - 12.0);
    p.circle_filled(pos2(x, rect.center().y), 6.0, theme::text1());
}

fn at(rect: Rect, pos: Pos2) -> f32 {
    ((pos.x - rect.left() - 6.0) / (rect.width() - 12.0).max(1.0)).clamp(0.0, 1.0)
}

/// A horizontal slider over 0..1.
pub fn slider(ui: &mut Ui, t: &mut f32, width: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click_and_drag());
    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        *t = at(rect, pos);
        resp.mark_changed();
    }
    let p = ui.painter();
    track(p, rect, 0.0, *t);
    thumb(p, rect, *t);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Two thumbs over 0..1: where a control starts and where it ends.
pub fn range(ui: &mut Ui, lo: &mut f32, hi: &mut f32, width: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click_and_drag());
    let which = resp.id.with("hi");
    if let Some(pos) = resp.interact_pointer_pos() {
        let t = at(rect, pos);
        if resp.drag_started() || resp.clicked() {
            let hi_nearer = (t - *hi).abs() < (t - *lo).abs();
            ui.data_mut(|d| d.insert_temp(which, hi_nearer));
        }
        if resp.dragged() || resp.clicked() {
            if ui.data(|d| d.get_temp::<bool>(which)).unwrap_or(false) {
                *hi = t;
            } else {
                *lo = t;
            }
            resp.mark_changed();
        }
    }
    let p = ui.painter();
    track(p, rect, *lo, *hi);
    thumb(p, rect, *lo);
    thumb(p, rect, *hi);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A small knob without words over 0..1: drag up or right to turn it up.
pub fn dial(ui: &mut Ui, t: &mut f32, size: f32, color: Color32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());
    if resp.dragged() {
        let d = resp.drag_delta();
        *t = (*t + (d.x - d.y) / 150.0).clamp(0.0, 1.0);
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let c = rect.center();
        let r = size / 2.0 - 2.0;
        let (a0, a1) = (0.75 * PI, 2.25 * PI);
        arc(p, c, r, a0, a1, Stroke::new(3.0, theme::field()));
        arc(p, c, r, a0, a0 + (a1 - a0) * t.clamp(0.0, 1.0), Stroke::new(3.0, color));
        let hot = resp.hovered() || resp.dragged();
        p.circle_filled(c, r - 4.5, if hot { theme::raised_hover() } else { theme::hover() });
        let a = a0 + (a1 - a0) * *t;
        let dir = vec2(a.cos(), a.sin());
        p.line_segment([c + dir * (r * 0.2), c + dir * (r - 5.5)], Stroke::new(1.75, theme::text2()));
    }
    resp.on_hover_cursor(CursorIcon::Grab)
}

/// A [`knob`] whose name is in `name_color` (amber: the hovered control turns it).
pub fn knob_named(
    ui: &mut Ui,
    value: &mut f32,
    info: &ParamInfo,
    color: Color32,
    small: bool,
    name_color: Color32,
) -> Response {
    knob_sized(ui, value, info, color, small, name_color)
}

fn knob_sized(
    ui: &mut Ui,
    value: &mut f32,
    info: &ParamInfo,
    color: Color32,
    small: bool,
    name_color: Color32,
) -> Response {
    if matches!(info.unit, Unit::Choice) && !info.choices.is_empty() {
        return choice(ui, value, info);
    }
    let (w, h, r, stroke, inner, top) =
        if small { (60.0, 76.0, 15.0, 4.0, 8.5, 21.0) } else { (72.0, 88.0, 18.0, 5.0, 10.5, 26.0) };
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let mut t = info.to_normalized(*value);
    if resp.dragged() {
        let d = resp.drag_delta();
        t = (t + (d.x - d.y) / 150.0).clamp(0.0, 1.0);
        *value = info.from_normalized(t);
        resp.mark_changed();
    }
    if resp.double_clicked() {
        *value = info.default;
        t = info.to_normalized(*value);
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let c = pos2(rect.center().x, rect.top() + top);
        let (a0, a1) = (0.75 * PI, 2.25 * PI);
        arc(p, c, r, a0, a1, Stroke::new(stroke, theme::field()));
        arc(p, c, r, a0, a0 + (a1 - a0) * t, Stroke::new(stroke, color));
        p.circle_filled(
            c,
            inner,
            if resp.hovered() || resp.dragged() { theme::raised_hover() } else { theme::hover() },
        );
        let max = rect.width() + 4.0;
        let (name_y, value_y, size) = if small { (40.0, 56.0, 11.5) } else { (56.0, 72.0, 12.0) };
        theme::text_max(p, pos2(c.x, rect.top() + name_y), Align2::CENTER_TOP, info.name, size, 400.0, name_color, max);
        let v = info.format(*value);
        theme::text_max(
            p,
            pos2(c.x, rect.top() + value_y),
            Align2::CENTER_TOP,
            &v,
            size + 1.0,
            600.0,
            theme::text1(),
            max,
        );
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Slider, true, info.name));
    resp.on_hover_text(format!("{}: drag to change, double-click to reset", info.name))
}

fn choice(ui: &mut Ui, value: &mut f32, info: &ParamInfo) -> Response {
    ui.vertical(|ui| {
        ui.set_width(124.0);
        ui.add_space(8.0);
        label(ui, info.name);
        let mut i = value.round().max(0.0) as usize;
        let options: Vec<(usize, String)> = info.choices.iter().enumerate().map(|(k, c)| (k, c.to_string())).collect();
        let changed = choose(ui, info.id, &mut i, &options, 118.0);
        let mut resp = ui.response();
        if changed {
            *value = i as f32;
            resp.mark_changed();
        }
        resp
    })
    .inner
}

pub fn arc(p: &Painter, c: Pos2, r: f32, a0: f32, a1: f32, stroke: Stroke) {
    let n = 32;
    let pts: Vec<Pos2> =
        (0..=n).map(|i| a0 + (a1 - a0) * i as f32 / n as f32).map(|a| c + vec2(a.cos(), a.sin()) * r).collect();
    p.add(Shape::line(pts, stroke));
}

/// A small label on a fill (`K1` on amber: mapped to hardware).
pub fn chip(ui: &mut Ui, text: &str, fill: Color32, color: Color32) -> Response {
    let g = theme::galley(ui.painter(), text, 12.0, 650.0, 220.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, 22.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, fill);
    p.galley(rect.center() - g.size() / 2.0, g, color);
    resp
}

/// The position under the pointer on a ruler: a line from `top` to `bottom` at `x`, named on a
/// chip at the top that stays inside `within`.
pub fn cursor(p: &Painter, x: f32, top: f32, bottom: f32, label: &str, within: Rect) {
    p.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, theme::text1()));
    let g = theme::galley(p, label, 11.0, 600.0, 300.0);
    let w = g.size().x + 16.0;
    let cx = x.clamp(within.left() + w / 2.0, (within.right() - w / 2.0).max(within.left() + w / 2.0));
    let chip = Rect::from_center_size(pos2(cx, top + 9.0), vec2(w, 18.0));
    p.rect_filled(chip, 6.0, theme::hover());
    p.galley(chip.center() - g.size() / 2.0, g, theme::text1());
}

/// A dashed rounded outline.
pub fn dashed(p: &Painter, rect: Rect, radius: f32, color: Color32) {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (rect.right() - r, rect.top() + r, -PI / 2.0),
        (rect.right() - r, rect.bottom() - r, 0.0),
        (rect.left() + r, rect.bottom() - r, PI / 2.0),
        (rect.left() + r, rect.top() + r, PI),
    ];
    let mut pts = Vec::with_capacity(30);
    for (cx, cy, a0) in corners {
        for i in 0..=6 {
            let a = a0 + PI / 2.0 * i as f32 / 6.0;
            pts.push(pos2(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    if let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    p.extend(Shape::dashed_line(&pts, Stroke::new(1.5, color), 5.0, 4.0));
}

/// A dashed box that says what goes in it; it lights up while something is dragged over it.
pub fn drop_zone(ui: &mut Ui, size: Vec2, text: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let over = egui::DragAndDrop::has_any_payload(ui.ctx()) && resp.contains_pointer();
    let p = ui.painter();
    if over {
        p.rect_filled(rect, 10.0, theme::accent().gamma_multiply(0.08));
    }
    dashed(p, rect.shrink(0.75), 10.0, if over { theme::accent() } else { theme::dash() });
    let color = if over || resp.hovered() { theme::text2() } else { theme::text3() };
    let g = theme::galley_wrap(p, text, 12.5, 400.0, (rect.width() - 24.0).max(20.0));
    let tall = g.size().y > 20.0 || rect.height() > 70.0;
    // The galley is centered on the x it is painted at.
    let icon = if tall {
        let top = rect.center().y - (g.size().y + 22.0) / 2.0;
        let icon = Rect::from_center_size(pos2(rect.center().x, top + 8.0), Vec2::splat(16.0));
        p.galley(pos2(rect.center().x, top + 22.0), g, color);
        icon
    } else {
        let w = g.size().x + 20.0;
        let left = rect.center().x - w / 2.0;
        p.galley(pos2(left + 20.0 + g.size().x / 2.0, rect.center().y - g.size().y / 2.0), g, color);
        Rect::from_center_size(pos2(left + 7.0, rect.center().y), Vec2::splat(13.0))
    };
    icons::paint(p, icon, Icon::Plus, color);
    resp
}

/// A status light.
pub fn dot(ui: &mut Ui, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
    resp
}

/// An icon on a rounded tile.
pub fn paint_tile(p: &Painter, rect: Rect, icon: Icon, bg: Color32, fg: Color32) {
    p.rect_filled(rect, (rect.width() * 0.25).round(), bg);
    icons::paint(p, Rect::from_center_size(rect.center(), rect.size() * 0.6), icon, fg);
}

pub fn tile(ui: &mut Ui, icon: Icon, bg: Color32, fg: Color32, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_tile(ui.painter(), rect, icon, bg, fg);
    resp
}

/// A count on a red pill.
pub fn badge(p: &Painter, center: Pos2, count: usize) {
    let text = count.to_string();
    let g = theme::galley(p, &text, 12.0, 650.0, 60.0);
    let rect = Rect::from_center_size(center, vec2((g.size().x + 12.0).max(20.0), 20.0));
    p.rect_filled(rect, 10.0, theme::problem_fill());
    p.galley(rect.center() - g.size() / 2.0, g, theme::problem_light());
}

/// A screen title.
pub fn title(ui: &mut Ui, text: &str) -> Response {
    ui.label(theme::tw(text, 22.0, 700.0, 92.0))
}

/// A section heading.
pub fn heading(ui: &mut Ui, text: &str) -> Response {
    ui.label(theme::t(text, 16.0, 650.0))
}

/// A dim line of help; wraps.
pub fn hint(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(theme::t(text, 12.5, 400.0).color(theme::text3())).wrap())
}

/// A field label.
pub fn label(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(theme::t(text, 12.5, 400.0).color(theme::text3())).truncate())
}

/// A cable between two parts of a chain: pink carries MIDI, cyan carries audio.
pub fn cable(p: &Painter, a: Pos2, b: Pos2, midi: bool) {
    let color = if midi { theme::midi().color } else { theme::audio().color };
    p.line_segment([a, b], Stroke::new(2.0, color));
}

/// The first letter in upper case: messages from the system read as sentences.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// "3:05".
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// "C3" for MIDI note 60.
pub fn note_name(n: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES.get(usize::from(n % 12)).unwrap_or(&"?"), i32::from(n) / 12 - 2)
}

fn is_black(n: u8) -> bool {
    matches!(n % 12, 1 | 3 | 6 | 8 | 10)
}

/// Horizontal span of `note` on a keyboard drawn by [`keyboard`] in `rect`.
pub fn key_span(rect: Rect, low: u8, white_keys: usize, note: u8) -> (f32, f32) {
    let w = rect.width() / white_keys.max(1) as f32;
    let whites = (low..note).filter(|n| !is_black(*n)).count() as f32;
    let x = rect.left() + whites * w;
    if is_black(note) { (x - w * 0.32, x + w * 0.32) } else { (x, x + w) }
}

/// Piano keys from `low` for `white_keys` white keys. `lit` keys are drawn pressed, in their
/// color; `mouse` tracks the key under the pointer. Returns notes pressed (`true`) and
/// released.
pub fn keyboard(
    ui: &mut Ui,
    low: u8,
    white_keys: usize,
    lit: &[(u8, Color32)],
    mouse: &mut Option<u8>,
    height: f32,
) -> Vec<(u8, bool)> {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    let w = width / white_keys.max(1) as f32;
    let p = ui.painter();
    let color = |n: u8| lit.iter().find(|(k, _)| *k == n).map(|(_, c)| *c);
    let mut whites = Vec::new();
    let mut blacks = Vec::new();
    let mut note = low;
    let mut x = rect.left();
    while whites.len() < white_keys && note < 128 {
        if is_black(note) {
            blacks.push((note, Rect::from_min_size(pos2(x - w * 0.32, rect.top()), vec2(w * 0.64, height * 0.6))));
        } else {
            whites.push((note, Rect::from_min_size(pos2(x, rect.top()), vec2(w - 1.0, height))));
            x += w;
        }
        note += 1;
    }
    p.rect_filled(rect, egui::CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 }, theme::key_edge());
    let bottom = egui::CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 };
    for (n, r) in &whites {
        p.rect_filled(*r, bottom, color(*n).unwrap_or(theme::key_white()));
        if n % 12 == 0 {
            theme::text(
                p,
                r.center_bottom() - vec2(0.0, 5.0),
                Align2::CENTER_BOTTOM,
                &note_name(*n),
                10.0,
                600.0,
                theme::key_label(),
            );
        }
    }
    for (n, r) in &blacks {
        p.rect_filled(*r, egui::CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, color(*n).unwrap_or(theme::key_black()));
    }
    let mut out = Vec::new();
    let pressed = resp.is_pointer_button_down_on();
    let hit = resp
        .interact_pointer_pos()
        .and_then(|pos| blacks.iter().chain(whites.iter()).find(|(_, r)| r.contains(pos)).map(|(n, _)| *n));
    match (pressed, hit) {
        (true, Some(n)) if *mouse != Some(n) => {
            if let Some(c) = mouse.replace(n) {
                out.push((c, false));
            }
            out.push((n, true));
        }
        (true, Some(_)) => {}
        _ => {
            if let Some(c) = mouse.take() {
                out.push((c, false));
            }
        }
    }
    out
}
