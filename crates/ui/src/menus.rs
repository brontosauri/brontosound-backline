//! Right-click menus (long-press on touch). A menu is built when it opens, from what was clicked;
//! picking a row gives its [`Cmd`]. Rows are 32 tall, 44 on touch, with the shortcut on the right
//! and an optional second line: disabled rows use it to say why.

use crate::actions::Cmd;
use crate::icons::{self, Icon};
use crate::{theme, widgets};
use egui::{
    Align2, Color32, Context, CursorIcon, Frame, Id, Margin, Pos2, Rect, Sense, Shadow, Stroke, Ui, Vec2, pos2, vec2,
};

pub(crate) enum Row {
    Item(Item),
    Sep,
    /// Says what the menu acts on.
    Title(String),
}

pub(crate) struct Item {
    icon: Option<Icon>,
    text: String,
    key: Option<String>,
    why: Option<String>,
    check: bool,
    enabled: bool,
    danger: bool,
    /// While the pointer is on it, the timeline shows what it would do.
    preview: bool,
    sub: Vec<Row>,
    cmd: Option<Cmd>,
}

/// A row that runs `cmd`.
pub(crate) fn item(icon: Icon, text: impl Into<String>, cmd: Cmd) -> Item {
    Item {
        icon: Some(icon),
        text: text.into(),
        key: None,
        why: None,
        check: false,
        enabled: true,
        danger: false,
        preview: false,
        sub: Vec::new(),
        cmd: Some(cmd),
    }
}

/// A row that opens `rows`.
pub(crate) fn sub(icon: Icon, text: impl Into<String>, rows: Vec<Row>) -> Item {
    Item { sub: rows, cmd: None, ..item(icon, text, Cmd::Clear) }
}

impl Item {
    pub(crate) fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub(crate) fn check(mut self, on: bool) -> Self {
        self.check = on;
        self
    }

    pub(crate) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub(crate) fn preview(mut self) -> Self {
        self.preview = true;
        self
    }

    /// Disabled, saying why.
    pub(crate) fn off(mut self, why: impl Into<String>) -> Self {
        self.enabled = false;
        self.why = Some(why.into());
        self
    }

    pub(crate) fn row(self) -> Row {
        Row::Item(self)
    }
}

pub(crate) struct Menu {
    pos: Pos2,
    width: f32,
    rows: Vec<Row>,
    /// The row whose submenu is open.
    open: Option<(usize, Pos2)>,
    /// When the pointer left the open row and its submenu.
    left: Option<f64>,
}

impl Menu {
    pub(crate) fn new(pos: Pos2, width: f32, rows: Vec<Row>) -> Self {
        Self { pos, width, rows, open: None, left: None }
    }
}

/// What a frame of the menu gave.
#[derive(Default)]
pub(crate) struct Shown {
    pub(crate) picked: Option<Cmd>,
    pub(crate) preview: bool,
}

const SUB_WIDTH: f32 = 200.0;
/// Seconds a submenu waits for the pointer: the way to it can cross other rows.
const SUB_WAIT: f64 = 0.2;

fn frame() -> Frame {
    let shadow = Shadow { offset: [0, 14], blur: 32, spread: 0, color: Color32::from_black_alpha(140) };
    Frame::new()
        .fill(theme::menu())
        .stroke(Stroke::new(1.0, theme::menu_line()))
        .corner_radius(10)
        .shadow(shadow)
        .inner_margin(Margin::same(6))
}

/// One row's look.
fn paint_row(ui: &Ui, rect: Rect, it: &Item, hot: bool, big: bool) {
    let p = ui.painter();
    if hot && it.enabled {
        p.rect_filled(rect, 7.0, theme::menu_selected());
    }
    let fade = if it.enabled { 1.0 } else { 0.45 };
    let color = if it.danger { theme::problem_text() } else { theme::text1() }.gamma_multiply(fade);
    let size = if big { 18.0 } else { 16.0 };
    let top = if it.why.is_some() { rect.top() + 8.0 + size / 2.0 } else { rect.center().y };
    if let Some(icon) = it.icon {
        let r = Rect::from_center_size(pos2(rect.left() + 10.0 + size / 2.0, top), Vec2::splat(size));
        icons::paint(p, r, icon, if it.danger { theme::problem_text() } else { theme::text2() }.gamma_multiply(fade));
    }
    let x = rect.left() + 20.0 + size;
    let mut right = rect.right() - 10.0;
    if !it.sub.is_empty() {
        let r = Rect::from_center_size(pos2(right - 7.0, rect.center().y), Vec2::splat(14.0));
        icons::paint(p, r, Icon::Right, theme::text3().gamma_multiply(fade));
        right -= 20.0;
    }
    if it.check {
        let r = Rect::from_center_size(pos2(right - 8.0, top), Vec2::splat(16.0));
        icons::paint(p, r, Icon::Check, theme::accent());
        right -= 22.0;
    }
    if let Some(k) = it.key.as_ref().filter(|_| !big) {
        right = widgets::kbd(p, pos2(right, top), Align2::RIGHT_CENTER, k).left() - 8.0;
    }
    let font = if big { 15.0 } else { 13.5 };
    theme::text_max(p, pos2(x, top), Align2::LEFT_CENTER, &it.text, font, 600.0, color, right - x);
    if let Some(why) = &it.why {
        let at = pos2(x, top + 10.0);
        let g = theme::galley_left(p, why, 12.0, 500.0, rect.right() - x - 10.0);
        p.galley(at, g, theme::detail());
    }
}

/// Height of a row of `width`.
fn height(ui: &Ui, it: &Item, width: f32, big: bool) -> f32 {
    let base: f32 = if big { 44.0 } else { 32.0 };
    match &it.why {
        Some(why) => {
            let g = theme::galley_left(ui.painter(), why, 12.0, 500.0, width - 46.0);
            base.max(26.0 + g.size().y + 8.0)
        }
        None => base,
    }
}

/// How tall `rows` are.
fn total(ui: &Ui, rows: &[Row], width: f32, big: bool) -> f32 {
    let each = rows.iter().map(|r| match r {
        Row::Sep => 7.0,
        Row::Title(_) => 24.0,
        Row::Item(it) => height(ui, it, width - 12.0, big),
    });
    each.map(|h| h + 2.0).sum()
}

/// Draws `rows`; a row with a submenu reports itself in `opens`.
fn rows(
    ui: &mut Ui,
    rows: &[Row],
    width: f32,
    big: bool,
    open: Option<usize>,
    out: &mut Shown,
    opens: &mut Option<(usize, Pos2)>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.set_width(width - 12.0);
    for (k, row) in rows.iter().enumerate() {
        match row {
            Row::Sep => {
                let (r, _) = ui.allocate_exact_size(vec2(width - 12.0, 7.0), Sense::hover());
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(r.left() + 2.0, r.center().y), vec2(r.width() - 4.0, 1.0)),
                    0.0,
                    theme::menu_line(),
                );
            }
            Row::Title(t) => {
                let (r, _) = ui.allocate_exact_size(vec2(width - 12.0, 24.0), Sense::hover());
                let at = pos2(r.left() + 10.0, r.center().y);
                theme::text_max(
                    ui.painter(),
                    at,
                    Align2::LEFT_CENTER,
                    t,
                    12.0,
                    600.0,
                    theme::text3(),
                    r.width() - 20.0,
                );
            }
            Row::Item(it) => {
                let size = vec2(width - 12.0, height(ui, it, width - 12.0, big));
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let hot = resp.hovered() || (open == Some(k) && !it.sub.is_empty());
                paint_row(ui, rect, it, hot, big);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MenuItem, it.enabled, &it.text));
                if resp.hovered() {
                    out.preview |= it.preview && it.enabled;
                    ui.ctx().set_cursor_icon(if it.enabled { CursorIcon::PointingHand } else { CursorIcon::Default });
                }
                if !it.enabled {
                    continue;
                }
                if !it.sub.is_empty() && (resp.hovered() || resp.clicked()) {
                    *opens = Some((k, pos2(rect.right() + 8.0, rect.top() - 6.0)));
                }
                if resp.clicked() {
                    out.picked = it.cmd.clone();
                }
            }
        }
    }
}

/// Shows the menu in `slot`; a pick, a click outside or Esc closes it.
pub(crate) fn show(ctx: &Context, slot: &mut Option<Menu>, big: bool) -> Shown {
    let mut out = Shown::default();
    let Some(menu) = slot else { return out };
    let room = ctx.content_rect().height() - 16.0;
    let mut opens = None;
    let mut area = egui::Area::new(Id::unique("menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain(true)
        .show(ctx, |ui| {
            frame().show(ui, |ui| {
                let tall = total(ui, &menu.rows, menu.width, big).min(room - 12.0);
                let area = egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall);
                area.id_salt("menu_rows").show(ui, |ui| {
                    rows(ui, &menu.rows, menu.width, big, menu.open.map(|o| o.0), &mut out, &mut opens);
                });
            });
        })
        .response
        .rect;
    menu.open = opens.or(menu.open);
    let mut stays = opens.is_some();
    if let Some((k, pos, Row::Item(it))) = menu.open.and_then(|(k, pos)| menu.rows.get(k).map(|r| (k, pos, r))) {
        let id = Id::unique(("menu_sub", k));
        let shown = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(pos).constrain(true).show(ctx, |ui| {
            frame().show(ui, |ui| {
                let tall = total(ui, &it.sub, SUB_WIDTH, big).min(room - 12.0);
                let area = egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall);
                area.id_salt("menu_sub_rows").show(ui, |ui| {
                    rows(ui, &it.sub, SUB_WIDTH, big, None, &mut out, &mut None);
                });
            });
        });
        area = area.union(shown.response.rect);
        stays |= shown.response.contains_pointer();
    }
    // A finger that lifted is nowhere: only a mouse leaves.
    let (now, hover) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
    if stays || big || hover.is_none() || menu.open.is_none() {
        menu.left = None;
    } else if now - *menu.left.get_or_insert(now) >= SUB_WAIT {
        (menu.open, menu.left) = (None, None);
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(SUB_WAIT));
    }
    let outside = ctx.input(|i| i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| area.contains(p)));
    // A long-press that goes on moving lifts what it held.
    let lifted = egui::DragAndDrop::has_any_payload(ctx) && ctx.input(|i| i.pointer.is_decidedly_dragging());
    if out.picked.is_some() || outside || lifted || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *slot = None;
    }
    out
}
