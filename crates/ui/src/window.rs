//! The window's own frame on the desktop, with no system title bar: rounded corners and a 1 px
//! edge, resize grips along the border, and a top bar that moves the window. Maximized or full
//! screen: square corners, no edge, no grips.

use crate::icons::{self, Icon};
use crate::theme;
use egui::viewport::ResizeDirection as Dir;
use egui::{
    Area, Color32, Context, CornerRadius, CursorIcon, Id, LayerId, Order, Rect, Response, Sense, Stroke, StrokeKind,
    Ui, Vec2, ViewportCommand, pos2, vec2,
};

const RADIUS: u8 = 12;

fn maximized(ctx: &Context) -> bool {
    ctx.input(|i| {
        let v = i.viewport();
        v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false)
    })
}

/// How round the window's corners are: square when the system draws the frame, or maximized.
pub(crate) fn radius(ctx: &Context, frameless: bool) -> u8 {
    if frameless && !maximized(ctx) { RADIUS } else { 0 }
}

/// Rounds the top corners of a panel's frame.
pub(crate) fn top(r: u8) -> CornerRadius {
    CornerRadius { nw: r, ne: r, sw: 0, se: 0 }
}

/// Dragging `bar` moves the window; a double click maximizes or restores it.
pub(crate) fn drag(ui: &Ui, bar: &Response) {
    if bar.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if bar.double_clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized(ui.ctx())));
    }
}

/// Close, maximize and minimize, laid out right to left, then a rule before what comes next.
pub(crate) fn controls(ui: &mut Ui) {
    let max = maximized(ui.ctx());
    let buttons = [
        (Icon::Close, "Close", ViewportCommand::Close),
        (
            if max { Icon::Restore } else { Icon::Maximize },
            if max { "Restore" } else { "Maximize" },
            ViewportCommand::Maximized(!max),
        ),
        (Icon::Minus, "Minimize", ViewportCommand::Minimized(true)),
    ];
    ui.spacing_mut().item_spacing.x = 4.0;
    for (icon, label, cmd) in buttons {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
        let p = ui.painter();
        let close = icon == Icon::Close;
        let color = match (resp.hovered(), close) {
            (true, true) => {
                p.circle_filled(rect.center(), 15.0, Color32::from_rgb(0xD9, 0x36, 0x36));
                Color32::WHITE
            }
            (true, false) => {
                p.circle_filled(rect.center(), 15.0, theme::header_hover());
                theme::on_header()
            }
            _ => theme::on_header_muted(),
        };
        icons::paint(p, Rect::from_center_size(rect.center(), Vec2::splat(14.0)), icon, color);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if resp.clicked() {
            ui.ctx().send_viewport_cmd(cmd);
        }
    }
    ui.add_space(6.0);
    let (rule, _) = ui.allocate_exact_size(vec2(1.0, 22.0), Sense::hover());
    ui.painter().rect_filled(rule, 0.0, theme::header_rule());
    ui.add_space(4.0);
}

/// The edge and the resize grips, above everything else. Nothing when maximized.
pub(crate) fn border(ctx: &Context, frameless: bool) {
    if radius(ctx, frameless) == 0 {
        return;
    }
    let all = ctx.content_rect();
    let edge = if theme::light() { Color32::from_black_alpha(41) } else { Color32::from_white_alpha(26) };
    let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("window_edge")));
    p.rect_stroke(all, RADIUS, Stroke::new(1.0, edge), StrokeKind::Inside);
    // 6 px along the sides, 12 px squares at the corners.
    let (e, c) = (6.0, 12.0);
    let (l, r, t, b) = (all.left(), all.right(), all.top(), all.bottom());
    let grips = [
        (Dir::North, Rect::from_min_max(pos2(l + c, t), pos2(r - c, t + e)), CursorIcon::ResizeNorth),
        (Dir::South, Rect::from_min_max(pos2(l + c, b - e), pos2(r - c, b)), CursorIcon::ResizeSouth),
        (Dir::West, Rect::from_min_max(pos2(l, t + c), pos2(l + e, b - c)), CursorIcon::ResizeWest),
        (Dir::East, Rect::from_min_max(pos2(r - e, t + c), pos2(r, b - c)), CursorIcon::ResizeEast),
        (Dir::NorthWest, Rect::from_min_size(pos2(l, t), Vec2::splat(c)), CursorIcon::ResizeNorthWest),
        (Dir::NorthEast, Rect::from_min_size(pos2(r - c, t), Vec2::splat(c)), CursorIcon::ResizeNorthEast),
        (Dir::SouthWest, Rect::from_min_size(pos2(l, b - c), Vec2::splat(c)), CursorIcon::ResizeSouthWest),
        (Dir::SouthEast, Rect::from_min_size(pos2(r - c, b - c), Vec2::splat(c)), CursorIcon::ResizeSouthEast),
    ];
    for (i, (dir, rect, cursor)) in grips.into_iter().enumerate() {
        Area::new(Id::unique("window_grip").with(i)).order(Order::Foreground).fixed_pos(rect.min).show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(rect.size(), Sense::drag());
            if resp.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
            }
            resp.on_hover_cursor(cursor);
        });
    }
}
