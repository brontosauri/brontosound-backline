//! Line icons on a 24-unit grid, drawn with the painter.

use egui::epaint::{CubicBezierShape, PathStroke};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Soundcheck,
    Keyboard,
    Song,
    List,
    Surface,
    Settings,
    Start,
    Play,
    Pause,
    Stop,
    Next,
    Plus,
    Minus,
    More,
    Down,
    Up,
    Right,
    Left,
    Pencil,
    Close,
    Search,
    Check,
    Alert,
    Audio,
    Midi,
    Scene,
    Tempo,
    Folder,
    Lock,
    Unlock,
    Speaker,
    Mute,
    Headphones,
    Interface,
    Pulse,
    Live,
    Grip,
    Star,
    Trash,
    Loop,
    Panic,
    Refresh,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Split,
    Ungroup,
    Power,
    Replace,
    Silence,
    DeleteTime,
    Zoom,
    All,
    Point,
    Flag,
    Open,
    Arrow,
    Warn,
    Reveal,
    Draw,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Share,
    Sun,
    Moon,
    Maximize,
    Restore,
}

/// Maps the 24-unit grid into a rect.
struct Pen<'a> {
    p: &'a Painter,
    origin: Pos2,
    scale: f32,
    stroke: Stroke,
}

type Pt = (f32, f32);

impl Pen<'_> {
    fn at(&self, (x, y): Pt) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    fn pts(&self, pts: &[Pt]) -> Vec<Pos2> {
        pts.iter().map(|&q| self.at(q)).collect()
    }

    fn line(&self, pts: &[Pt]) {
        self.p.add(Shape::line(self.pts(pts), self.stroke));
    }

    fn closed(&self, pts: &[Pt]) {
        self.p.add(Shape::closed_line(self.pts(pts), self.stroke));
    }

    fn fill(&self, pts: &[Pt]) {
        self.p.add(Shape::convex_polygon(self.pts(pts), self.stroke.color, Stroke::NONE));
    }

    fn circle(&self, c: Pt, r: f32) {
        self.p.circle_stroke(self.at(c), r * self.scale, self.stroke);
    }

    fn dot(&self, c: Pt, r: f32) {
        self.p.circle_filled(self.at(c), r * self.scale, self.stroke.color);
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let rect = Rect::from_min_size(self.at((x, y)), vec2(w, h) * self.scale);
        self.p.rect_stroke(rect, r * self.scale, self.stroke, StrokeKind::Middle);
    }

    fn rect_fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let rect = Rect::from_min_size(self.at((x, y)), vec2(w, h) * self.scale);
        self.p.rect_filled(rect, r * self.scale, self.stroke.color);
    }

    /// `before`, then an arc around `c` from angle `a0` to `a1` (radians, clockwise on screen),
    /// then `after`, as one line.
    fn arc(&self, before: &[Pt], c: Pt, r: f32, a0: f32, a1: f32, after: &[Pt]) {
        let n = 16;
        let mut pts = self.pts(before);
        pts.extend((0..=n).map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            self.at((c.0 + r * a.cos(), c.1 + r * a.sin()))
        }));
        pts.extend(self.pts(after));
        self.p.add(Shape::line(pts, self.stroke));
    }
}

/// Draws `icon` centered in `rect`.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let scale = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - vec2(12.0, 12.0) * scale;
    let pen = Pen { p, origin, scale, stroke: Stroke::new((2.0 * scale).max(1.25), color) };
    use Icon as I;
    for s in strokes(icon) {
        pen.line(s);
    }
    match icon {
        I::Cut => {
            pen.circle((6.0, 7.0), 2.5);
            pen.circle((6.0, 17.0), 2.5);
            pen.line(&[(8.1, 8.4), (20.0, 18.0)]);
            pen.line(&[(8.1, 15.6), (20.0, 6.0)]);
        }
        I::Power => {
            pen.line(&[(12.0, 3.5), (12.0, 10.5)]);
            pen.arc(&[], (12.0, 13.5), 7.0, -0.95, 4.09, &[]);
        }
        I::Zoom => {
            pen.circle((10.5, 10.5), 6.5);
            pen.line(&[(20.0, 20.0), (15.2, 15.2)]);
            pen.line(&[(8.0, 10.5), (13.0, 10.5)]);
            pen.line(&[(10.5, 8.0), (10.5, 13.0)]);
        }
        I::Point => {
            pen.circle((12.0, 12.0), 3.0);
            pen.line(&[(3.0, 12.0), (9.0, 12.0)]);
            pen.line(&[(15.0, 12.0), (21.0, 12.0)]);
        }
        I::Paste
        | I::Copy
        | I::Duplicate
        | I::Split
        | I::Ungroup
        | I::Replace
        | I::Silence
        | I::DeleteTime
        | I::All
        | I::Flag
        | I::Arrow
        | I::Warn
        | I::Reveal
        | I::Draw
        | I::Open => {}
        I::Share => {
            pen.circle((6.0, 12.0), 2.5);
            pen.circle((17.5, 6.0), 2.5);
            pen.circle((17.5, 18.0), 2.5);
            pen.line(&[(8.2, 10.8), (15.3, 7.2)]);
            pen.line(&[(8.2, 13.2), (15.3, 16.8)]);
        }
        I::Soundcheck => {
            pen.circle((12.0, 12.0), 9.0);
            pen.line(&[(8.0, 12.5), (10.7, 15.2), (16.5, 9.5)]);
        }
        I::Keyboard => {
            pen.rect(3.0, 5.0, 18.0, 14.0, 2.5);
            pen.line(&[(8.5, 5.0), (8.5, 13.0)]);
            pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
            pen.line(&[(15.5, 5.0), (15.5, 13.0)]);
        }
        I::Song => {
            pen.line(&[(9.0, 18.0), (9.0, 6.5), (19.0, 4.0), (19.0, 15.5)]);
            pen.circle((6.5, 18.0), 2.5);
            pen.circle((16.5, 15.5), 2.5);
        }
        I::List => {
            for y in [6.0, 12.0, 18.0] {
                pen.line(&[(9.0, y), (20.0, y)]);
                pen.dot((4.5, y), 1.4);
            }
        }
        I::Surface => {
            pen.rect(3.0, 6.0, 18.0, 12.0, 2.5);
            pen.circle((8.0, 11.0), 1.8);
            pen.circle((13.0, 11.0), 1.8);
            pen.line(&[(17.5, 9.5), (17.5, 14.5)]);
        }
        I::Settings => {
            pen.line(&[(4.0, 7.0), (13.0, 7.0)]);
            pen.line(&[(17.0, 7.0), (20.0, 7.0)]);
            pen.line(&[(4.0, 17.0), (7.0, 17.0)]);
            pen.line(&[(11.0, 17.0), (20.0, 17.0)]);
            pen.circle((15.0, 7.0), 2.0);
            pen.circle((9.0, 17.0), 2.0);
        }
        I::Start => {
            pen.line(&[(6.0, 5.5), (6.0, 18.5)]);
            pen.fill(&[(18.5, 5.5), (18.5, 18.5), (9.0, 12.0)]);
        }
        I::Play => pen.fill(&[(8.0, 5.5), (18.5, 12.0), (8.0, 18.5)]),
        I::Pause => {
            pen.rect_fill(6.5, 5.0, 4.0, 14.0, 1.2);
            pen.rect_fill(13.5, 5.0, 4.0, 14.0, 1.2);
        }
        I::Stop => pen.rect_fill(6.5, 6.5, 11.0, 11.0, 1.5),
        I::Next => {
            pen.fill(&[(5.5, 5.5), (15.0, 12.0), (5.5, 18.5)]);
            pen.line(&[(18.0, 5.5), (18.0, 18.5)]);
        }
        I::Plus => {
            pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
            pen.line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        I::Minus => pen.line(&[(5.0, 12.0), (19.0, 12.0)]),
        I::More => {
            for x in [5.5, 12.0, 18.5] {
                pen.dot((x, 12.0), 1.7);
            }
        }
        I::Down => pen.line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        I::Up => pen.line(&[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]),
        I::Right => pen.line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        I::Left => pen.line(&[(15.0, 6.0), (9.0, 12.0), (15.0, 18.0)]),
        I::Pencil => pen.closed(&[(4.0, 20.0), (8.0, 20.0), (19.0, 9.0), (15.0, 5.0), (4.0, 16.0)]),
        I::Close => {
            pen.line(&[(6.0, 6.0), (18.0, 18.0)]);
            pen.line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        I::Sun => {
            pen.circle((12.0, 12.0), 4.0);
            for i in 0..8 {
                let a = i as f32 * PI / 4.0;
                let (c, s) = (a.cos(), a.sin());
                pen.line(&[(12.0 + 6.5 * c, 12.0 + 6.5 * s), (12.0 + 9.0 * c, 12.0 + 9.0 * s)]);
            }
        }
        I::Moon => {
            pen.arc(&[], (12.0, 12.0), 8.0, 0.209, 4.503, &[]);
            pen.arc(&[], (16.5, 7.5), 7.0, 3.637, 1.075, &[]);
        }
        I::Maximize => pen.rect(6.0, 6.0, 12.0, 12.0, 2.5),
        I::Restore => {
            pen.rect(4.0, 8.0, 12.0, 12.0, 2.0);
            pen.line(&[(8.0, 8.0), (8.0, 4.0), (20.0, 4.0), (20.0, 16.0), (16.0, 16.0)]);
        }
        I::Search => {
            pen.circle((11.0, 11.0), 6.5);
            pen.line(&[(16.0, 16.0), (20.0, 20.0)]);
        }
        I::Check => pen.line(&[(5.0, 12.5), (9.5, 17.0), (19.0, 7.5)]),
        I::Alert => {
            pen.circle((12.0, 12.0), 9.0);
            pen.line(&[(12.0, 7.5), (12.0, 13.0)]);
            pen.dot((12.0, 16.5), 1.2);
        }
        I::Audio => {
            pen.line(&[(3.0, 12.0), (5.0, 12.0)]);
            for (x, h) in [(7.0, 4.0), (11.0, 7.0), (15.0, 3.0), (19.0, 1.0)] {
                pen.line(&[(x, 12.0 - h), (x, 12.0 + h)]);
            }
        }
        I::Midi => {
            pen.line(&[(4.5, 7.0), (10.5, 7.0)]);
            pen.line(&[(9.5, 12.0), (18.5, 12.0)]);
            pen.line(&[(5.5, 17.0), (10.5, 17.0)]);
        }
        I::Scene => {
            pen.closed(&[(12.0, 4.0), (20.0, 8.0), (12.0, 12.0), (4.0, 8.0)]);
            pen.line(&[(4.0, 12.0), (12.0, 16.0), (20.0, 12.0)]);
            pen.line(&[(4.0, 16.0), (12.0, 20.0), (20.0, 16.0)]);
        }
        I::Tempo => {
            pen.closed(&[(9.0, 3.0), (15.0, 3.0), (18.5, 21.0), (5.5, 21.0)]);
            pen.line(&[(12.0, 15.0), (17.0, 7.0)]);
        }
        I::Folder => pen.closed(&[
            (3.0, 6.5),
            (3.6, 5.4),
            (5.0, 5.0),
            (9.0, 5.0),
            (11.0, 7.0),
            (19.0, 7.0),
            (20.4, 7.6),
            (21.0, 9.0),
            (21.0, 17.0),
            (20.4, 18.4),
            (19.0, 19.0),
            (5.0, 19.0),
            (3.6, 18.4),
            (3.0, 17.0),
        ]),
        I::Lock => {
            pen.rect(5.0, 11.0, 14.0, 9.0, 2.0);
            pen.arc(&[(8.0, 11.0)], (12.0, 8.0), 4.0, PI, 2.0 * PI, &[(16.0, 11.0)]);
        }
        I::Unlock => {
            pen.rect(5.0, 11.0, 14.0, 9.0, 2.0);
            pen.arc(&[(8.0, 11.0)], (12.0, 8.0), 4.0, PI, 1.8 * PI, &[]);
        }
        I::Speaker | I::Mute => {
            pen.closed(&[(4.0, 9.5), (7.5, 9.5), (12.0, 6.0), (12.0, 18.0), (7.5, 14.5), (4.0, 14.5)]);
            if icon == I::Mute {
                pen.line(&[(15.5, 9.5), (20.5, 14.5)]);
                pen.line(&[(20.5, 9.5), (15.5, 14.5)]);
            } else {
                pen.arc(&[], (12.85, 12.0), 4.0, -0.85, 0.85, &[]);
                pen.arc(&[], (12.9, 12.0), 7.5, -0.82, 0.82, &[]);
            }
        }
        I::Headphones => {
            pen.arc(&[(4.0, 15.0)], (12.0, 12.0), 8.0, PI, 2.0 * PI, &[(20.0, 15.0)]);
            pen.rect(3.5, 14.0, 4.0, 6.0, 1.5);
            pen.rect(16.5, 14.0, 4.0, 6.0, 1.5);
        }
        I::Interface => {
            pen.rect(2.5, 7.5, 19.0, 9.0, 2.0);
            pen.circle((7.0, 12.0), 1.6);
            pen.circle((12.0, 12.0), 1.6);
            pen.line(&[(16.0, 12.0), (18.5, 12.0)]);
        }
        I::Pulse => pen.line(&[
            (3.0, 12.0),
            (6.0, 12.0),
            (8.0, 7.0),
            (11.0, 17.0),
            (14.0, 3.0),
            (17.0, 16.0),
            (19.0, 12.0),
            (21.0, 12.0),
        ]),
        I::Live => {
            pen.circle((12.0, 12.0), 9.5);
            pen.dot((12.0, 12.0), 5.0);
        }
        I::Grip => {
            for (x, y) in [(9.0, 6.0), (15.0, 6.0), (9.0, 12.0), (15.0, 12.0), (9.0, 18.0), (15.0, 18.0)] {
                pen.dot((x, y), 1.6);
            }
        }
        I::Star => {
            let outer = [(12.0, 3.5), (20.4, 9.6), (17.2, 19.5), (6.8, 19.5), (3.6, 9.6)];
            let inner = [(14.6, 8.8), (16.2, 13.7), (12.0, 16.8), (7.8, 13.7), (9.4, 8.8)];
            let before = inner.iter().cycle().skip(4);
            for ((o, i), b) in outer.iter().zip(&inner).zip(before) {
                pen.fill(&[(12.0, 12.3), *b, *o, *i]);
            }
        }
        I::Trash => {
            pen.line(&[(4.0, 7.0), (20.0, 7.0)]);
            pen.line(&[(9.0, 7.0), (9.0, 4.5), (15.0, 4.5), (15.0, 7.0)]);
            pen.line(&[(6.5, 7.0), (7.5, 20.0), (16.5, 20.0), (17.5, 7.0)]);
        }
        I::Loop => {
            pen.line(&[(17.0, 3.0), (20.0, 6.0), (17.0, 9.0)]);
            pen.arc(&[(4.0, 12.0)], (7.0, 9.0), 3.0, PI, 1.5 * PI, &[(20.0, 6.0)]);
            pen.line(&[(7.0, 21.0), (4.0, 18.0), (7.0, 15.0)]);
            pen.arc(&[(20.0, 12.0)], (17.0, 15.0), 3.0, 0.0, 0.5 * PI, &[(4.0, 18.0)]);
        }
        I::Panic => {
            pen.closed(&[
                (8.5, 3.0),
                (15.5, 3.0),
                (21.0, 8.5),
                (21.0, 15.5),
                (15.5, 21.0),
                (8.5, 21.0),
                (3.0, 15.5),
                (3.0, 8.5),
            ]);
            pen.line(&[(9.0, 9.0), (15.0, 15.0)]);
            pen.line(&[(15.0, 9.0), (9.0, 15.0)]);
        }
        I::Refresh => {
            pen.arc(&[], (12.0, 12.0), 8.0, -0.12, -5.6, &[]);
            pen.line(&[(20.0, 5.0), (20.0, 11.0), (14.0, 11.0)]);
        }
    }
}

/// The app's mark: an amber tile with a wave.
/// Icons drawn from a path of straight lines on the 24 grid: each list is one stroke.
fn strokes(icon: Icon) -> &'static [&'static [Pt]] {
    match icon {
        Icon::Paste => &[
            &[(9.0, 3.5), (15.0, 3.5), (15.0, 6.5), (9.0, 6.5), (9.0, 3.5)],
            &[(7.5, 5.0), (5.5, 5.0), (5.5, 20.5), (18.5, 20.5), (18.5, 5.0), (16.5, 5.0)],
        ],
        Icon::Copy => &[
            &[(8.0, 8.0), (19.0, 8.0), (19.0, 19.0), (8.0, 19.0), (8.0, 8.0)],
            &[(16.0, 8.0), (16.0, 5.0), (5.0, 5.0), (5.0, 16.0), (8.0, 16.0)],
        ],
        Icon::Duplicate => &[
            &[(8.0, 8.0), (19.0, 8.0), (19.0, 19.0), (8.0, 19.0), (8.0, 8.0)],
            &[(16.0, 8.0), (16.0, 5.0), (5.0, 5.0), (5.0, 16.0), (8.0, 16.0)],
            &[(13.5, 11.0), (13.5, 16.0)],
            &[(11.0, 13.5), (16.0, 13.5)],
        ],
        Icon::Split => &[
            &[(12.0, 3.0), (12.0, 21.0)],
            &[(8.0, 8.0), (4.0, 12.0), (8.0, 16.0)],
            &[(16.0, 8.0), (20.0, 12.0), (16.0, 16.0)],
        ],
        Icon::Ungroup => &[
            &[(12.0, 3.5), (20.5, 8.0), (12.0, 12.5), (3.5, 8.0), (12.0, 3.5)],
            &[(3.5, 13.0), (6.5, 14.6)],
            &[(17.5, 14.6), (20.5, 13.0)],
            &[(9.5, 16.3), (12.0, 17.6), (14.5, 16.3)],
        ],
        Icon::Warn => &[
            &[(12.0, 4.5), (20.5, 19.5), (3.5, 19.5), (12.0, 4.5)],
            &[(12.0, 10.0), (12.0, 14.0)],
            &[(12.0, 16.8), (12.0, 17.0)],
        ],
        Icon::Arrow => &[&[(5.0, 12.0), (19.0, 12.0)], &[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)]],
        Icon::Replace => &[&[(4.0, 8.0), (17.0, 8.0), (14.0, 5.0)], &[(20.0, 16.0), (7.0, 16.0), (10.0, 19.0)]],
        Icon::Silence => &[
            &[(5.0, 5.0), (5.0, 19.0)],
            &[(19.0, 5.0), (19.0, 19.0)],
            &[(12.0, 9.0), (12.0, 15.0)],
            &[(9.0, 12.0), (15.0, 12.0)],
        ],
        Icon::DeleteTime => &[&[(5.0, 5.0), (5.0, 19.0)], &[(19.0, 5.0), (19.0, 19.0)], &[(9.0, 12.0), (15.0, 12.0)]],
        Icon::All => &[
            &[(4.0, 8.0), (4.0, 4.0), (8.0, 4.0)],
            &[(16.0, 4.0), (20.0, 4.0), (20.0, 8.0)],
            &[(20.0, 16.0), (20.0, 20.0), (16.0, 20.0)],
            &[(8.0, 20.0), (4.0, 20.0), (4.0, 16.0)],
        ],
        Icon::Flag => &[&[(6.0, 21.0), (6.0, 4.0)], &[(6.0, 4.0), (16.0, 4.0), (14.0, 7.5), (16.0, 11.0), (6.0, 11.0)]],
        Icon::Reveal => &[
            &[(14.0, 4.0), (20.0, 4.0), (20.0, 10.0)],
            &[(20.0, 4.0), (11.0, 13.0)],
            &[(18.0, 14.0), (18.0, 19.0), (5.0, 19.0), (5.0, 6.0), (10.0, 6.0)],
        ],
        Icon::Draw => &[
            &[(4.0, 20.0), (8.5, 20.0), (19.0, 9.5), (14.5, 5.0), (4.0, 15.5), (4.0, 20.0)],
            &[(12.5, 7.0), (17.0, 11.5)],
        ],
        Icon::Open => &[
            &[(4.0, 20.0), (8.5, 20.0), (19.0, 9.5), (14.5, 5.0), (4.0, 15.5), (4.0, 20.0)],
            &[(12.5, 7.0), (17.0, 11.5)],
        ],
        _ => &[],
    }
}

pub fn logo(p: &Painter, rect: Rect) {
    let s = rect.width() / 26.0;
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * s;
    p.rect_filled(rect, 7.0 * s, crate::theme::accent());
    let stroke = PathStroke::new(2.2 * s, crate::theme::on_accent());
    for [a, b, c, d] in [
        [(5.0, 17.5), (7.5, 17.5), (8.2, 8.5), (11.5, 8.5)],
        [(11.5, 8.5), (14.8, 8.5), (14.5, 15.0), (17.0, 15.0)],
        [(17.0, 15.0), (18.6, 15.0), (19.4, 13.6), (21.0, 13.6)],
    ] {
        let pts = [at(a.0, a.1), at(b.0, b.1), at(c.0, c.1), at(d.0, d.1)];
        p.add(CubicBezierShape::from_points_stroke(pts, false, Color32::TRANSPARENT, stroke.clone()));
    }
}
