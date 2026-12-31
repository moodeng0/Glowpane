//! A small drawing kit on top of Direct2D, which is part of Windows. Sizes are in "points", so everything
//! stays the same size on screens with a different zoom level.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::lighting::effects::Rgb;

// ---- Colors and shapes ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const WHITE: Color = Color::hex(0xFFFFFF);
    pub const BLACK: Color = Color::hex(0x000000);
    pub const CLEAR: Color = Color::argb(0);

    /// A solid color, written like 0xFF8800.
    pub const fn hex(code: u32) -> Color {
        Color::argb(0xFF00_0000 | code)
    }

    /// A see-through color. The first two digits say how solid it is.
    pub const fn argb(code: u32) -> Color {
        Color { a: (code >> 24) as u8, r: (code >> 16) as u8, g: (code >> 8) as u8, b: code as u8 }
    }

    pub const fn alpha(self, a: u8) -> Color {
        Color { a, ..self }
    }

    fn to_d2d(self, fade: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: self.a as f32 / 255.0 * fade,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    /// Bigger by this much on every side. A minus number makes it smaller.
    pub fn grow(&self, by: f32) -> Rect {
        rect(self.x - by, self.y - by, (self.w + by * 2.0).max(0.0), (self.h + by * 2.0).max(0.0))
    }
    pub fn shift(&self, x: f32, y: f32) -> Rect {
        rect(self.x + x, self.y + y, self.w, self.h)
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
    fn rounded(self, round: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: self.to_d2d(), radiusX: round, radiusY: round }
    }
}

fn v(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

impl From<Rgb> for Color {
    fn from(c: Rgb) -> Color {
        Color { r: c.r, g: c.g, b: c.b, a: 255 }
    }
}

/// What to fill a shape with.
pub enum Paint<'a> {
    Solid(Color),
    /// Colors along a line from one point to another.
    Line((f32, f32), (f32, f32), &'a [(f32, Color)]),
    /// Colors from a middle point out to an edge: middle, how far across, how far down.
    Round((f32, f32), f32, f32, &'a [(f32, Color)]),
    /// A picture stretched over an area, and how solid it is.
    Picture(&'a ID2D1Bitmap, Rect, f32),
}

impl From<Color> for Paint<'_> {
    fn from(color: Color) -> Self {
        Paint::Solid(color)
    }
}

// ---- Text ----

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Text,
    Bold,
    /// Windows' own set of small symbols.
    Icons,
    /// The letters on the keyboard picture.
    Keys,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Font {
    pub face: Face,
    pub size: f32,
}

pub const fn font(face: Face, size: f32) -> Font {
    Font { face, size }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Fit {
    /// One line, as wide as it needs.
    Free,
    /// One line that ends in … if it's too long.
    Trim,
    /// As many lines as it needs.
    Wrap,
    /// Like Wrap, with every line in the middle.
    WrapCenter,
}

#[derive(PartialEq, Eq, Hash)]
struct TextKey {
    text: String,
    face: Face,
    size: u32,
    width: u32,
    line: u32,
    fit: Fit,
}

// ---- Things that are shared by every window ----

pub struct Tools {
    pub d2d: ID2D1Factory1,
    write: IDWriteFactory,
    text_family: HSTRING,
    icon_family: HSTRING,
    round_ends: ID2D1StrokeStyle,
    dashes: ID2D1StrokeStyle,
    texts: RefCell<HashMap<TextKey, IDWriteTextLayout>>,
    shapes: RefCell<HashMap<&'static str, ID2D1Geometry>>,
}

impl Tools {
    pub fn new() -> Result<Rc<Tools>> {
        unsafe {
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let mut fonts = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            let first_of = |names: &[&str]| {
                let has = |name: &str| {
                    let (mut place, mut exists) = (0, Default::default());
                    let Some(fonts) = &fonts else { return false };
                    fonts.FindFamilyName(&HSTRING::from(name), &mut place, &mut exists).is_ok() && exists.as_bool()
                };
                HSTRING::from(*names.iter().find(|n| has(n)).unwrap_or(&"Segoe UI"))
            };

            let base: ID2D1Factory = d2d.cast()?;
            let ends = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                ..Default::default()
            };
            let dashed = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_CUSTOM, miterLimit: 10.0, ..Default::default() };
            Ok(Rc::new(Tools {
                round_ends: base.CreateStrokeStyle(&ends, None)?,
                dashes: base.CreateStrokeStyle(&dashed, Some(&[4.0, 3.0]))?,
                text_family: first_of(&["Segoe UI Variable Text", "Segoe UI"]),
                icon_family: first_of(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]),
                texts: RefCell::default(),
                shapes: RefCell::default(),
                d2d,
                write,
            }))
        }
    }

    /// Lays out some text, or finds it again if it was needed before.
    fn text(&self, text: &str, font: Font, width: f32, line: f32, fit: Fit) -> Result<IDWriteTextLayout> {
        let width = if fit == Fit::Free { 10_000.0 } else { width.max(0.0) };
        let key = TextKey {
            text: text.to_string(),
            face: font.face,
            size: font.size.to_bits(),
            width: width.to_bits(),
            line: line.to_bits(),
            fit,
        };
        let mut texts = self.texts.borrow_mut();
        if let Some(ready) = texts.get(&key) {
            return Ok(ready.clone());
        }
        if texts.len() > 500 {
            texts.clear(); // sliders and resizing make lots of one-off texts
        }
        let layout = unsafe {
            let (family, weight) = match font.face {
                Face::Text => (&self.text_family, DWRITE_FONT_WEIGHT_NORMAL),
                Face::Bold => (&self.text_family, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                Face::Icons => (&self.icon_family, DWRITE_FONT_WEIGHT_NORMAL),
                Face::Keys => (&HSTRING::from("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            };
            let format =
                self.write.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, font.size, w!("en-us"))?;
            if !matches!(fit, Fit::Wrap | Fit::WrapCenter) {
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            if fit == Fit::WrapCenter {
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            if line > 0.0 {
                format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.78)?;
            }
            if fit == Fit::Trim {
                let dots = self.write.CreateEllipsisTrimmingSign(&format)?;
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                format.SetTrimming(&trimming, &dots)?;
            }
            let letters: Vec<u16> = text.encode_utf16().collect();
            self.write.CreateTextLayout(&letters, &format, width, 10_000.0)?
        };
        texts.insert(key, layout.clone());
        Ok(layout)
    }

    /// How wide and tall some text is.
    pub fn measure(&self, text: &str, font: Font) -> (f32, f32) {
        self.measure_in(text, font, 0.0, 0.0, Fit::Free)
    }

    pub fn measure_in(&self, text: &str, font: Font, width: f32, line: f32, fit: Fit) -> (f32, f32) {
        let mut size = DWRITE_TEXT_METRICS::default();
        if let Ok(layout) = self.text(text, font, width, line, fit) {
            unsafe {
                let _ = layout.GetMetrics(&mut size);
            }
        }
        (size.widthIncludingTrailingWhitespace, size.height)
    }

    /// Turns a drawing written as text, like "M0,0 L10,5 Z", into a shape. It knows M, L, H, V, C, S and Z.
    pub fn shape(&self, drawing: &str) -> Result<ID2D1Geometry> {
        let mut words = Vec::new();
        for part in drawing.split([' ', ',']).filter(|p| !p.is_empty()) {
            let first = part.chars().next().unwrap_or(' ');
            if first.is_ascii_alphabetic() {
                words.push(first.to_string());
                if part.len() > 1 {
                    words.push(part[1..].to_string());
                }
            } else {
                words.push(part.to_string());
            }
        }

        self.path(|pen| {
            let mut words = words.iter().peekable();
            let mut command = 'M';
            let (mut x, mut y, mut handle) = (0.0f32, 0.0f32, (0.0f32, 0.0f32));
            while let Some(word) = words.peek() {
                if let Some(letter) = word.chars().next().filter(|c| c.is_ascii_alphabetic()) {
                    command = letter;
                    words.next();
                    if command == 'Z' {
                        pen.close();
                        continue;
                    }
                }
                let mut next = || words.next().and_then(|n| n.parse::<f32>().ok()).unwrap_or(0.0);
                match command {
                    'M' => {
                        (x, y) = (next(), next());
                        pen.move_to(x, y);
                        command = 'L';
                        continue;
                    }
                    'H' => x = next(),
                    'V' => y = next(),
                    'L' => (x, y) = (next(), next()),
                    'C' | 'S' => {
                        let from = if command == 'C' { (next(), next()) } else { (2.0 * x - handle.0, 2.0 * y - handle.1) };
                        handle = (next(), next());
                        (x, y) = (next(), next());
                        pen.curve_to(from, handle, (x, y));
                        continue;
                    }
                    _ => {
                        next();
                        continue;
                    }
                }
                pen.line_to(x, y);
            }
        })
    }

    /// The same as `shape`, but it's only worked out the first time.
    pub fn kept_shape(&self, drawing: &'static str) -> Result<ID2D1Geometry> {
        if let Some(ready) = self.shapes.borrow().get(drawing) {
            return Ok(ready.clone());
        }
        let shape = self.shape(drawing)?;
        self.shapes.borrow_mut().insert(drawing, shape.clone());
        Ok(shape)
    }

    /// Draws a shape by hand.
    pub fn path(&self, draw: impl FnOnce(&mut Pen)) -> Result<ID2D1Geometry> {
        unsafe {
            let shape = self.d2d.CreatePathGeometry()?;
            let sink: ID2D1GeometrySink = shape.Open()?.cast()?;
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let mut pen = Pen { sink, is_open: false };
            draw(&mut pen);
            pen.finish(false);
            pen.sink.Close()?;
            shape.cast()
        }
    }
}

pub struct Pen {
    sink: ID2D1GeometrySink,
    is_open: bool,
}

impl Pen {
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.finish(false);
        unsafe { self.sink.BeginFigure(v(x, y), D2D1_FIGURE_BEGIN_FILLED) };
        self.is_open = true;
    }
    pub fn line_to(&mut self, x: f32, y: f32) {
        unsafe { self.sink.AddLine(v(x, y)) };
    }
    pub fn curve_to(&mut self, a: (f32, f32), b: (f32, f32), end: (f32, f32)) {
        let curve = D2D1_BEZIER_SEGMENT { point1: v(a.0, a.1), point2: v(b.0, b.1), point3: v(end.0, end.1) };
        unsafe { self.sink.AddBezier(&curve) };
    }
    /// Half a circle or an oval, going clockwise.
    pub fn half_oval_to(&mut self, x: f32, y: f32, across: f32, down: f32) {
        let arc = D2D1_ARC_SEGMENT {
            point: v(x, y),
            size: D2D_SIZE_F { width: across, height: down },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        };
        unsafe { self.sink.AddArc(&arc) };
    }
    pub fn rounded_box(&mut self, area: Rect, round: f32, backwards: bool) {
        let (l, t, r, b) = (area.x, area.y, area.right(), area.bottom());
        let k = round * 0.4477; // makes a curve look like part of a circle
        self.move_to(l + round, t);
        if backwards {
            self.curve_to((l + k, t), (l, t + k), (l, t + round));
            self.line_to(l, b - round);
            self.curve_to((l, b - k), (l + k, b), (l + round, b));
            self.line_to(r - round, b);
            self.curve_to((r - k, b), (r, b - k), (r, b - round));
            self.line_to(r, t + round);
            self.curve_to((r, t + k), (r - k, t), (r - round, t));
        } else {
            self.line_to(r - round, t);
            self.curve_to((r - k, t), (r, t + k), (r, t + round));
            self.line_to(r, b - round);
            self.curve_to((r, b - k), (r - k, b), (r - round, b));
            self.line_to(l + round, b);
            self.curve_to((l + k, b), (l, b - k), (l, b - round));
            self.line_to(l, t + round);
            self.curve_to((l, t + k), (l + k, t), (l + round, t));
        }
        self.close();
    }
    pub fn close(&mut self) {
        self.finish(true);
    }
    fn finish(&mut self, close: bool) {
        if self.is_open {
            unsafe { self.sink.EndFigure(if close { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN }) };
            self.is_open = false;
        }
    }
}

// ---- Drawing ----

#[derive(Clone, Copy, PartialEq)]
pub enum Stroke {
    Plain,
    RoundEnds,
}

type GradientKey = Vec<(u32, Color, u32)>;

pub struct Canvas {
    pub target: ID2D1RenderTarget,
    pub tools: Rc<Tools>,
    brush: ID2D1SolidColorBrush,
    moves: Vec<Matrix3x2>,
    // The ones used in this frame and the one before it. Each takes some graphics memory, and moving lights make
    // new ones all the time.
    gradients: RefCell<[HashMap<GradientKey, ID2D1GradientStopCollection>; 2]>,
    pictures: HashMap<u32, ID2D1Bitmap>,
    /// Makes everything drawn from now on more see-through. 1 is normal.
    pub fade: f32,
}

impl Canvas {
    pub fn new(target: ID2D1RenderTarget, tools: Rc<Tools>) -> Result<Canvas> {
        let brush = unsafe {
            // Clear-edged gray text. The colored kind only works on solid backgrounds.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.CreateSolidColorBrush(&Color::WHITE.to_d2d(1.0), None)?
        };
        Ok(Canvas { target, tools, brush, moves: vec![Matrix3x2::identity()], gradients: RefCell::default(), pictures: HashMap::new(), fade: 1.0 })
    }

    /// Starts a new frame.
    pub fn clear(&self) {
        let mut kept = self.gradients.borrow_mut();
        kept.swap(0, 1);
        kept[0].clear();
        unsafe { self.target.Clear(Some(&Color::CLEAR.to_d2d(1.0))) };
    }

    // Finds or makes the brush for a paint. The plain one is shared, because it's used thousands of times a second.
    fn with_brush(&self, paint: Paint, draw: impl FnOnce(&ID2D1Brush)) {
        unsafe {
            let stops_of = |stops: &[(f32, Color)]| {
                let key: Vec<_> = stops.iter().map(|(at, c)| (at.to_bits(), *c, self.fade.to_bits())).collect();
                let mut kept = self.gradients.borrow_mut();
                if let Some(ready) = kept[0].get(&key).cloned().or_else(|| kept[1].remove(&key)) {
                    kept[0].insert(key, ready.clone());
                    return Ok(ready);
                }
                let list: Vec<_> = stops.iter().map(|(at, c)| D2D1_GRADIENT_STOP { position: *at, color: c.to_d2d(self.fade) }).collect();
                let made = self.target.CreateGradientStopCollection(&list, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                kept[0].insert(key, made.clone());
                Ok(made)
            };
            let brush: Result<ID2D1Brush> = match paint {
                Paint::Solid(color) => {
                    if color.a == 0 {
                        return;
                    }
                    self.brush.SetColor(&color.to_d2d(self.fade));
                    self.brush.cast()
                }
                Paint::Line(from, to, stops) => stops_of(stops).and_then(|stops| {
                    let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v(from.0, from.1), endPoint: v(to.0, to.1) };
                    self.target.CreateLinearGradientBrush(&line, None, &stops)?.cast()
                }),
                Paint::Round(middle, across, down, stops) => stops_of(stops).and_then(|stops| {
                    let round = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: v(middle.0, middle.1),
                        radiusX: across,
                        radiusY: down,
                        ..Default::default()
                    };
                    self.target.CreateRadialGradientBrush(&round, None, &stops)?.cast()
                }),
                Paint::Picture(picture, area, strength) => {
                    let size = picture.GetSize();
                    let place = D2D1_BRUSH_PROPERTIES {
                        opacity: strength * self.fade,
                        transform: Matrix3x2 {
                            m11: area.w / size.width,
                            m22: area.h / size.height,
                            m31: area.x,
                            m32: area.y,
                            ..Default::default()
                        },
                    };
                    let edges = D2D1_BITMAP_BRUSH_PROPERTIES {
                        extendModeX: D2D1_EXTEND_MODE_CLAMP,
                        extendModeY: D2D1_EXTEND_MODE_CLAMP,
                        interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    };
                    self.target.CreateBitmapBrush(picture, Some(&edges), Some(&place)).and_then(|b| b.cast())
                }
            };
            if let Ok(brush) = brush {
                draw(&brush);
            }
        }
    }

    pub fn fill_rect<'a>(&self, area: Rect, paint: impl Into<Paint<'a>>) {
        self.with_brush(paint.into(), |b| unsafe { self.target.FillRectangle(&area.to_d2d(), b) });
    }

    pub fn fill<'a>(&self, area: Rect, round: f32, paint: impl Into<Paint<'a>>) {
        self.with_brush(paint.into(), |b| unsafe { self.target.FillRoundedRectangle(&area.rounded(round), b) });
    }

    pub fn outline<'a>(&self, area: Rect, round: f32, paint: impl Into<Paint<'a>>, width: f32) {
        self.with_brush(paint.into(), |b| unsafe { self.target.DrawRoundedRectangle(&area.rounded(round), b, width, None) });
    }

    /// Light around a box in colors from left to right, softer further out.
    pub fn halo(&self, area: Rect, round: f32, colors: &[(f32, Color)], reach: f32) {
        const RINGS: i32 = 14;
        self.with_brush(Paint::Line((area.x, 0.0), (area.right(), 0.0), colors), |b| unsafe {
            let width = reach / RINGS as f32;
            for ring in 0..RINGS {
                let (out, left) = ((ring as f32 + 0.5) * width, 1.0 - (ring as f32 + 0.5) / RINGS as f32);
                b.SetOpacity(0.5 * left * left);
                self.target.DrawRoundedRectangle(&area.grow(out).rounded(round + out), b, width, None);
            }
        });
    }

    /// The outline of a box, all of it inside the edge.
    pub fn border<'a>(&self, area: Rect, round: f32, paint: impl Into<Paint<'a>>, width: f32) {
        self.outline(area.grow(-width / 2.0), (round - width / 2.0).max(0.0), paint, width);
    }

    pub fn dashed(&self, area: Rect, round: f32, color: Color, width: f32) {
        self.with_brush(color.into(), |b| unsafe {
            self.target.DrawRoundedRectangle(&area.grow(-width / 2.0).rounded(round), b, width, &self.tools.dashes)
        });
    }

    pub fn oval<'a>(&self, middle: (f32, f32), across: f32, down: f32, paint: impl Into<Paint<'a>>) {
        let oval = D2D1_ELLIPSE { point: v(middle.0, middle.1), radiusX: across, radiusY: down };
        self.with_brush(paint.into(), |b| unsafe { self.target.FillEllipse(&oval, b) });
    }

    pub fn ring(&self, middle: (f32, f32), across: f32, down: f32, color: Color, width: f32) {
        let oval = D2D1_ELLIPSE { point: v(middle.0, middle.1), radiusX: across, radiusY: down };
        self.with_brush(color.into(), |b| unsafe { self.target.DrawEllipse(&oval, b, width, None) });
    }

    pub fn line(&self, from: (f32, f32), to: (f32, f32), color: Color, width: f32) {
        self.with_brush(color.into(), |b| unsafe { self.target.DrawLine(v(from.0, from.1), v(to.0, to.1), b, width, None) });
    }

    pub fn fill_shape<'a>(&self, shape: &ID2D1Geometry, paint: impl Into<Paint<'a>>) {
        self.with_brush(paint.into(), |b| unsafe { self.target.FillGeometry(shape, b, None) });
    }

    pub fn stroke_shape(&self, shape: &ID2D1Geometry, color: Color, width: f32, stroke: Stroke) {
        let style = match stroke {
            Stroke::Plain => None,
            Stroke::RoundEnds => Some(&self.tools.round_ends),
        };
        self.with_brush(color.into(), |b| unsafe { self.target.DrawGeometry(shape, b, width, style) });
    }

    // ---- Text ----

    pub fn text(&self, text: &str, x: f32, y: f32, font: Font, color: Color) {
        self.text_in(text, x, y, font, color, 0.0, 0.0, Fit::Free);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_in(&self, text: &str, x: f32, y: f32, font: Font, color: Color, width: f32, line: f32, fit: Fit) {
        if let Ok(layout) = self.tools.text(text, font, width, line, fit) {
            self.with_brush(color.into(), |b| unsafe { self.target.DrawTextLayout(v(x, y), &layout, b, D2D1_DRAW_TEXT_OPTIONS_NONE) });
        }
    }

    /// Text with its middle in the middle of a box.
    pub fn text_middle(&self, text: &str, area: Rect, font: Font, color: Color) {
        let (w, h) = self.tools.measure(text, font);
        self.text(text, area.x + (area.w - w) / 2.0, area.y + (area.h - h) / 2.0, font, color);
    }

    /// Text at the left of a box, halfway down.
    pub fn text_left(&self, text: &str, area: Rect, font: Font, color: Color) {
        let (_, h) = self.tools.measure(text, font);
        self.text_in(text, area.x, area.y + (area.h - h) / 2.0, font, color, area.w, 0.0, Fit::Trim);
    }

    pub fn text_right(&self, text: &str, area: Rect, font: Font, color: Color) {
        let (w, h) = self.tools.measure(text, font);
        self.text(text, area.right() - w, area.y + (area.h - h) / 2.0, font, color);
    }

    // ---- Moving, clipping and fading. Every push needs a pop. ----

    pub fn push_move(&mut self, change: Matrix3x2) {
        let now = change * self.moves[self.moves.len() - 1];
        self.moves.push(now);
        unsafe { self.target.SetTransform(&now) };
    }

    pub fn push_shift(&mut self, x: f32, y: f32) {
        self.push_move(Matrix3x2::translation(x, y));
    }

    pub fn push_scale(&mut self, x: f32, y: f32, middle: (f32, f32)) {
        self.push_move(Matrix3x2 { m11: x, m12: 0.0, m21: 0.0, m22: y, m31: middle.0 * (1.0 - x), m32: middle.1 * (1.0 - y) });
    }

    /// Turns by an angle in degrees.
    pub fn push_turn(&mut self, angle: f32, middle: (f32, f32)) {
        let (s, c) = angle.to_radians().sin_cos();
        let (x, y) = middle;
        self.push_move(Matrix3x2 { m11: c, m12: s, m21: -s, m22: c, m31: x - x * c + y * s, m32: y - x * s - y * c });
    }

    pub fn pop_move(&mut self) {
        self.moves.pop();
        unsafe { self.target.SetTransform(&self.moves[self.moves.len() - 1]) };
    }

    pub fn push_clip(&self, area: Rect) {
        unsafe { self.target.PushAxisAlignedClip(&area.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }

    pub fn pop_clip(&self) {
        unsafe { self.target.PopAxisAlignedClip() };
    }

    /// Only draws inside a shape, or draws everything as one see-through group.
    pub fn push_layer(&self, inside: Option<&ID2D1Geometry>, strength: f32) {
        let everything = rect(-1e6, -1e6, 2e6, 2e6);
        let mut layer = D2D1_LAYER_PARAMETERS {
            contentBounds: everything.to_d2d(),
            geometricMask: std::mem::ManuallyDrop::new(inside.cloned()),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: strength,
            ..Default::default()
        };
        unsafe {
            self.target.PushLayer(&layer, None);
            std::mem::ManuallyDrop::drop(&mut layer.geometricMask);
        }
    }

    pub fn pop_layer(&self) {
        unsafe { self.target.PopLayer() };
    }

    // ---- Pictures. Each has its own number, and stays until the canvas goes. ----

    /// A small moving picture. Leave out the spots to get the last one again.
    pub fn moving_picture(&mut self, number: u32, across: u32, down: u32, spots: Option<&[u32]>) -> Option<ID2D1Bitmap> {
        let kind = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            let picture = match self.pictures.get(&number) {
                Some(ready) => ready.clone(),
                None => {
                    spots?;
                    let made = self.target.CreateBitmap(D2D_SIZE_U { width: across, height: down }, None, 0, &kind).ok()?;
                    self.pictures.insert(number, made.clone());
                    made
                }
            };
            if let Some(spots) = spots {
                debug_assert_eq!(spots.len(), (across * down) as usize);
                picture.CopyFromMemory(None, spots.as_ptr().cast(), across * 4).ok()?;
            }
            Some(picture)
        }
    }

    /// Something that never changes. It's drawn once, and after that it's just a picture.
    pub fn still_picture(&mut self, number: u32, w: f32, h: f32, draw: impl FnOnce(&mut Canvas)) -> Option<ID2D1Bitmap> {
        if let Some(ready) = self.pictures.get(&number) {
            let size = unsafe { ready.GetSize() };
            if (size.width - w).abs() < 1.5 && (size.height - h).abs() < 1.5 {
                return Some(ready.clone());
            }
        }
        let made = self.bake(w, h, draw).ok()?;
        self.pictures.insert(number, made.clone());
        Some(made)
    }

    fn bake(&self, w: f32, h: f32, draw: impl FnOnce(&mut Canvas)) -> Result<ID2D1Bitmap> {
        unsafe {
            let size = D2D_SIZE_F { width: w, height: h };
            let sheet = self.target.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)?;
            let mut canvas = Canvas::new(sheet.cast()?, self.tools.clone())?;
            sheet.BeginDraw();
            canvas.clear();
            draw(&mut canvas);
            sheet.EndDraw(None, None)?;
            sheet.GetBitmap()
        }
    }

    /// A soft shadow around a rounded box. Draw it before the box. It leaves the middle empty, so see-through
    /// boxes don't turn dark.
    pub fn soft_shadow(&mut self, area: Rect) {
        const CORNER: f32 = 6.0;
        const LOWER: f32 = 2.5;
        const REACH: i32 = 8;
        const ROOM: f32 = 11.0; // how far the shadow reaches past the box
        let sheet = area.grow(ROOM);
        // The same size of box always has the same shadow.
        let number = (area.w as u32) << 16 | (area.h as u32) << 1;
        let picture = self.still_picture(number, sheet.w, sheet.h, |c| {
            let inside = rect(ROOM, ROOM, area.w, area.h);
            let around = c.tools.path(|pen| {
                // Everything except the box: an outer edge one way round, and the box the other way round.
                pen.rounded_box(rect(0.0, 0.0, sheet.w, sheet.h), 0.0, false);
                pen.rounded_box(inside, CORNER, true);
            });
            let Ok(around) = around else { return };
            c.push_layer(Some(&around), 1.0);
            let shade = |strength: f32| Color::BLACK.alpha((150.0 * strength) as u8);
            // Rings that get fainter the further out they are, a little lower than the box.
            let lower = inside.shift(0.0, LOWER);
            c.fill(lower, CORNER, shade(1.0));
            for i in 0..REACH {
                let left = 1.0 - (i as f32 + 0.5) / REACH as f32;
                c.outline(lower.grow(i as f32 + 0.5), CORNER + i as f32, shade(left * left), 1.0);
            }
            c.pop_layer();
        });
        if let Some(picture) = picture {
            self.fill_rect(sheet, Paint::Picture(&picture, sheet, 1.0));
        }
    }
}
