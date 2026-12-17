//! Small vector artwork drawn at display DPI. No font-icon dependency.
use super::draw::*;

#[derive(Copy, Clone, Debug)]
pub enum Icon {
    Scan,
    Log,
    Box,
    Help,
    Folder,
    File,
    Copy,
    Search,
    Chevron,
    Restart,
    Shield,
    Back,
    Lock,
    Stop,
    Eye,
    Hidden,
    Sun,
    Moon,
    Done,
    Up,
    Down,
    Sort(bool),
    Warn,
    Info,
    Archive,
    Database,
    Media,
}

impl Canvas {
    pub fn brand(&self, x: i32, y: i32) {
        self.ellipse_alpha(r(x - 2, y - 2, 30, 30), TEAL, 22);
        self.poly(
            &[
                (x + 1, y + 7),
                (x + 13, y + 1),
                (x + 25, y + 7),
                (x + 13, y + 13),
            ],
            TEAL,
        );
        self.stroke_alpha(
            &[(x + 2, y + 13), (x + 13, y + 19), (x + 24, y + 13)],
            2.4,
            TEAL,
            210,
        );
        self.stroke_alpha(
            &[(x + 2, y + 19), (x + 13, y + 25), (x + 24, y + 19)],
            2.4,
            LILAC,
            205,
        );
    }
    pub fn icon(&self, which: Icon, area: Rect, color: Color) {
        let x = area.x + (area.w - 24) / 2;
        let y = area.y + (area.h - 24) / 2;
        let path = |pts: &[(i32, i32)]| {
            let p: Vec<_> = pts.iter().map(|(i, j)| (x + i, y + j)).collect();
            self.stroke(&p, 1.7, color);
        };
        let circle = |i, j, size| self.arc(r(x + i, y + j, size, size), 0., 360., 1.7, color);
        match which {
            Icon::Up => path(&[(7, 14), (12, 9), (17, 14)]),
            Icon::Down => path(&[(7, 10), (12, 15), (17, 10)]),
            Icon::Sort(up) => {
                path(&[(12, 5), (12, 19)]);
                if up {
                    path(&[(7, 10), (12, 5), (17, 10)])
                } else {
                    path(&[(7, 14), (12, 19), (17, 14)])
                }
            }
            Icon::Sun => {
                circle(8, 8, 8);
                for (a, b) in [
                    ((12, 2), (12, 4)),
                    ((12, 20), (12, 22)),
                    ((2, 12), (4, 12)),
                    ((20, 12), (22, 12)),
                    ((5, 5), (6, 6)),
                    ((18, 18), (19, 19)),
                    ((5, 19), (6, 18)),
                    ((18, 6), (19, 5)),
                ] {
                    path(&[a, b])
                }
            }
            Icon::Moon => {
                self.arc(r(x + 4, y + 4, 16, 16), 12., 246., 1.7, color);
                self.arc(r(x + 10, y, 14, 14), 65., 140., 1.7, color);
            }
            Icon::Done => {
                circle(4, 4, 16);
                path(&[(8, 12), (11, 15), (16, 9)]);
            }
            Icon::Warn | Icon::Info => {
                circle(4, 4, 16);
                let (low, high) = if matches!(which, Icon::Warn) {
                    (8, 12)
                } else {
                    (12, 16)
                };
                path(&[(12, low), (12, high)]);
                self.ellipse(r(x + 11, y + if low == 8 { 15 } else { 7 }, 2, 2), color);
            }
            Icon::Archive => {
                path(&[(5, 3), (19, 3), (19, 21), (5, 21), (5, 3)]);
                for i in [4, 8, 12] {
                    path(&[(12, i), (12, i + 1)]);
                }
                self.panel(r(x + 10, y + 16, 4, 2), 1, color, None);
            }
            Icon::Database => {
                self.arc(r(x + 4, y + 4, 16, 6), 0., 360., 1.6, color);
                for i in [9, 14] {
                    self.arc(r(x + 4, y + i, 16, 6), 0., 180., 1.6, color);
                }
                for i in [4, 20] {
                    path(&[(i, 7), (i, 17)])
                }
            }
            Icon::Media => {
                path(&[
                    (4, 5),
                    (20, 5),
                    (21, 6),
                    (21, 18),
                    (20, 19),
                    (4, 19),
                    (3, 18),
                    (3, 6),
                    (4, 5),
                ]);
                path(&[(10, 9), (15, 12), (10, 15), (10, 9)]);
            }
            Icon::Eye | Icon::Hidden => {
                path(&[
                    (2, 12),
                    (5, 8),
                    (9, 6),
                    (12, 5),
                    (15, 6),
                    (19, 8),
                    (22, 12),
                    (19, 16),
                    (15, 18),
                    (12, 19),
                    (9, 18),
                    (5, 16),
                    (2, 12),
                ]);
                circle(9, 9, 6);
                if matches!(which, Icon::Hidden) {
                    self.stroke(&[(x + 4, y + 4), (x + 20, y + 20)], 4., PAPER);
                    path(&[(4, 4), (20, 20)]);
                }
            }
            Icon::Scan => {
                path(&[(4, 9), (4, 5), (5, 4), (9, 4)]);
                path(&[(15, 4), (19, 4), (20, 5), (20, 9)]);
                path(&[(20, 15), (20, 19), (19, 20), (15, 20)]);
                path(&[(9, 20), (5, 20), (4, 19), (4, 15)]);
                path(&[(3, 12), (21, 12)]);
                path(&[(8, 16), (15, 16)]);
            }
            Icon::Log => {
                path(&[
                    (4, 10),
                    (4, 15),
                    (6, 18),
                    (9, 20),
                    (15, 20),
                    (18, 18),
                    (20, 15),
                    (20, 9),
                    (18, 6),
                    (15, 4),
                    (9, 4),
                    (6, 6),
                    (4, 9),
                ]);
                path(&[(12, 7), (12, 12), (15, 14)]);
            }
            Icon::Box => {
                path(&[(3, 5), (21, 5), (21, 9), (3, 9), (3, 5)]);
                path(&[(5, 10), (5, 19), (6, 20), (18, 20), (19, 19), (19, 10)]);
                path(&[(10, 13), (14, 13)]);
            }
            Icon::Folder => {
                path(&[
                    (3, 18),
                    (3, 6),
                    (4, 5),
                    (9, 5),
                    (11, 7),
                    (19, 7),
                    (20, 8),
                    (20, 10),
                ]);
                path(&[
                    (3, 18),
                    (6, 10),
                    (21, 10),
                    (19, 18),
                    (18, 19),
                    (4, 19),
                    (3, 18),
                ]);
            }
            Icon::File => {
                path(&[(6, 20), (6, 4), (14, 4), (19, 9), (19, 20), (6, 20)]);
                path(&[(14, 5), (14, 9), (18, 9)]);
                path(&[(10, 13), (15, 13)]);
                path(&[(10, 16), (14, 16)]);
            }
            Icon::Help => {
                circle(3, 3, 18);
                path(&[(9, 9), (10, 7), (13, 7), (15, 9), (15, 10), (12, 13)]);
                self.ellipse(r(x + 11, y + 15, 2, 2), color);
            }
            Icon::Copy => {
                path(&[(9, 9), (20, 9), (20, 20), (9, 20), (9, 9)]);
                path(&[(6, 15), (4, 15), (4, 4), (15, 4), (15, 6)]);
            }
            Icon::Search => {
                circle(4, 4, 12);
                path(&[(15, 15), (20, 20)]);
            }
            Icon::Chevron => path(&[(10, 7), (15, 12), (10, 17)]),
            Icon::Back => path(&[(15, 6), (9, 12), (15, 18)]),
            Icon::Restart => {
                self.arc(r(x + 5, y + 5, 14, 14), -155., 290., 1.7, color);
                path(&[(4, 4), (4, 10), (10, 10)]);
            }
            Icon::Shield => {
                path(&[
                    (12, 3),
                    (20, 6),
                    (19, 14),
                    (17, 17),
                    (12, 21),
                    (7, 17),
                    (5, 14),
                    (4, 6),
                    (12, 3),
                ]);
                path(&[(9, 12), (11, 14), (15, 10)]);
            }
            Icon::Lock => {
                path(&[(6, 10), (18, 10), (18, 19), (6, 19), (6, 10)]);
                self.arc(r(x + 8, y + 4, 8, 11), 180., 180., 1.7, color);
                path(&[(12, 14), (12, 15)]);
            }
            Icon::Stop => self.panel(r(x + 6, y + 6, 12, 12), 2, color, None),
        }
    }

    /// A folder drawn at display DPI. No external assets or background animation.
    pub fn illustration(&self, cx: i32, cy: i32) {
        let b = |x, y, w, h| r(cx + x, cy + y, w, h);
        for i in -11i32..=11 {
            for j in -4i32..=4 {
                let d = i * i + j * j * 3;
                if (23..=120).contains(&d) {
                    self.ellipse(
                        b(i * 14 - 1, j * 14 - 1, 2, 2),
                        if d < 65 { EDGE } else { FAINT },
                    );
                }
            }
        }
        self.ellipse_alpha(b(-74, -72, 148, 148), TEAL, 16);
        self.ellipse(b(-62, -60, 124, 124), TINT);
        self.panel(b(-44, -30, 39, 24), 6, TEAL, None);
        self.panel(b(-44, -21, 86, 54), 6, TEAL, None);
        self.panel(b(-36, -12, 72, 30), 3, PAPER, None);
        self.panel(b(-41, -5, 86, 42), 6, MINT, Some(TEAL));
        self.stroke(&[(cx - 31, cy + 6), (cx - 13, cy + 6)], 2., SEA);
        self.ellipse(b(5, 1, 42, 42), PAPER);
        self.arc(b(6, 2, 40, 40), 0., 360., 3.2, TEAL);
        self.stroke(&[(cx + 41, cy + 37), (cx + 54, cy + 50)], 5., TEAL);
        self.stroke(
            &[(cx + 19, cy + 22), (cx + 24, cy + 27), (cx + 34, cy + 16)],
            2.6,
            TEAL,
        );
        for (x, y, sz, col) in [(-66, 22, 4, TEAL), (58, -34, 4, GOLD), (-52, -46, 3, FILL)] {
            self.stroke(&[(cx + x - sz, cy + y), (cx + x + sz, cy + y)], 1.6, col);
            self.stroke(&[(cx + x, cy + y - sz), (cx + x, cy + y + sz)], 1.6, col);
        }
    }
}
