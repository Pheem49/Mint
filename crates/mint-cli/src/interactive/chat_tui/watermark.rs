//! Mintlet, Mint's leaf character, on the empty TUI transcript.
//! Same shape as `assets/characters/mintlet/svg/mint-*.svg`.
use super::*;
use std::time::Duration;

pub(super) const WATERMARK_WIDTH: u16 = 34;
pub(super) const WATERMARK_HEIGHT: u16 = 17;
const BLINK: Duration = Duration::from_millis(600);
const GREETING_STEP: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MintletFace {
    /// `>_`
    #[default]
    Prompt,
    /// `>` while the cursor is off
    PromptCursorOff,
    Wink,
    Happy,
}

/// The face to show, and how long until it changes. The cursor blinks at rest;
/// a click makes Mintlet wink, then smile.
pub(super) fn mintlet_face_at(
    idle: Duration,
    since_click: Option<Duration>,
) -> (MintletFace, Duration) {
    match since_click {
        Some(t) if t < GREETING_STEP => (MintletFace::Wink, GREETING_STEP - t),
        Some(t) if t < GREETING_STEP * 2 => (MintletFace::Happy, GREETING_STEP * 2 - t),
        _ => {
            let phase = idle.as_millis() % (BLINK.as_millis() * 2);
            let remaining = BLINK.as_millis() - phase % BLINK.as_millis();
            let face = if phase < BLINK.as_millis() {
                MintletFace::Prompt
            } else {
                MintletFace::PromptCursorOff
            };
            (face, Duration::from_millis(remaining as u64))
        }
    }
}

type Point = (f32, f32);

const LEAF_START: Point = (184.0, 8.0);
/// Cubic curves of the outline: two control points, then the end point. A
/// straight edge repeats its end point.
#[rustfmt::skip]
const LEAF: [[f32; 6]; 18] = [
    [160.0, 5.0, 140.0, 9.0, 125.0, 17.0],
    [124.0, 7.0, 124.0, 7.0, 124.0, 7.0],
    [106.0, 11.0, 90.0, 20.0, 79.0, 33.0],
    [77.0, 23.0, 77.0, 23.0, 77.0, 23.0],
    [60.0, 32.0, 46.0, 48.0, 39.0, 68.0],
    [33.0, 59.0, 33.0, 59.0, 33.0, 59.0],
    [20.0, 80.0, 12.0, 110.0, 19.0, 132.0],
    [22.0, 143.0, 27.0, 150.0, 33.0, 154.0],
    [24.0, 167.0, 17.0, 180.0, 14.0, 192.0],
    [12.0, 203.0, 27.0, 204.0, 29.0, 195.0],
    [34.0, 183.0, 41.0, 172.0, 50.0, 164.0],
    [78.0, 182.0, 115.0, 181.0, 139.0, 159.0],
    [131.0, 153.0, 131.0, 153.0, 131.0, 153.0],
    [150.0, 144.0, 165.0, 130.0, 173.0, 114.0],
    [163.0, 111.0, 163.0, 111.0, 163.0, 111.0],
    [174.0, 98.0, 183.0, 82.0, 186.0, 65.0],
    [176.0, 67.0, 176.0, 67.0, 176.0, 67.0],
    [183.0, 48.0, 186.0, 28.0, 184.0, 8.0],
];
const VIEW_SIZE: f32 = 208.0;
const VIEW_LEFT: f32 = -4.0;
const OUTLINE_RADIUS: f32 = 3.5;
const FACE_RADIUS: f32 = 6.5;

fn leaf_outline() -> Vec<Point> {
    const STEPS: usize = 4;
    let mut points = vec![LEAF_START];
    let mut start = LEAF_START;
    for [ax, ay, bx, by, ex, ey] in LEAF {
        for step in 1..=STEPS {
            let t = step as f32 / STEPS as f32;
            let u = 1.0 - t;
            let (s, a, b, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            points.push((
                s * start.0 + a * ax + b * bx + e * ex,
                s * start.1 + a * ay + b * by + e * ey,
            ));
        }
        start = (ex, ey);
    }
    points
}

fn face_strokes(face: MintletFace) -> &'static [&'static [Point]] {
    const CHEVRON: &[Point] = &[(66.0, 84.0), (88.0, 101.0), (66.0, 118.0)];
    match face {
        MintletFace::Prompt => &[CHEVRON, &[(103.0, 118.0), (134.0, 118.0)]],
        MintletFace::PromptCursorOff => &[CHEVRON],
        MintletFace::Wink => &[
            &[(72.0, 92.0), (72.0, 106.0)],
            &[(106.0, 101.0), (132.0, 101.0)],
        ],
        MintletFace::Happy => &[
            &[(58.0, 110.0), (71.0, 93.0), (84.0, 110.0)],
            &[(108.0, 110.0), (121.0, 93.0), (134.0, 110.0)],
        ],
    }
}

fn near_line(point: Point, line: &[Point], radius: f32) -> bool {
    line.windows(2).any(|ends| {
        let (a, b) = (ends[0], ends[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((point.0 - a.0) * dx + (point.1 - a.1) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (x, y) = (point.0 - a.0 - t * dx, point.1 - a.1 - t * dy);
        x * x + y * y <= radius * radius
    })
}

fn inside(point: Point, outline: &[Point]) -> bool {
    outline.windows(2).fold(false, |within, ends| {
        let (a, b) = (ends[0], ends[1]);
        let crosses = (a.1 > point.1) != (b.1 > point.1)
            && point.0 < (b.0 - a.0) * (point.1 - a.1) / (b.1 - a.1) + a.0;
        within != crosses
    })
}

/// Mintlet in braille dots, `height` rows tall and twice as wide.
pub(super) fn mintlet_watermark(face: MintletFace, height: usize) -> Text<'static> {
    // Bit of each dot in a braille cell, by row then column.
    const DOTS: [[u32; 2]; 4] = [[0, 3], [1, 4], [2, 5], [6, 7]];
    let height = height.clamp(1, WATERMARK_HEIGHT as usize);
    let scale = VIEW_SIZE / (height * 4) as f32;
    let outline = leaf_outline();
    let strokes = face_strokes(face);
    let filled = |x: usize, y: usize| {
        let point = (
            (x as f32 + 0.5) * scale + VIEW_LEFT,
            (y as f32 + 0.5) * scale,
        );
        (inside(point, &outline) || near_line(point, &outline, OUTLINE_RADIUS))
            && !strokes
                .iter()
                .any(|stroke| near_line(point, stroke, FACE_RADIUS))
    };
    let style = Style::default().fg(crate::terminal_theme::ACCENT);
    (0..height)
        .map(|row| {
            let cells = (0..height * 2)
                .map(|column| {
                    let mut bits = 0;
                    for (y, dots) in DOTS.iter().enumerate() {
                        for (x, dot) in dots.iter().enumerate() {
                            if filled(column * 2 + x, row * 4 + y) {
                                bits |= 1 << dot;
                            }
                        }
                    }
                    match bits {
                        0 => ' ',
                        _ => char::from_u32(0x2800 + bits).unwrap_or(' '),
                    }
                })
                .collect::<String>();
            Line::styled(cells, style)
        })
        .collect::<Vec<_>>()
        .into()
}
