//! A page's canvas, and drawing on it: shapes and text, with the fonts the program finds

use crate::gl::WebGl2RenderingContext;
use crate::page::HtmlElement;
use js_sys::{Function, Object};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use tiny_skia::{Color, FillRule, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Transform};
use wasm_bindgen::{Clamped, JsCast, JsValue, class};

class!(HtmlCanvasElement: HtmlElement, "HtmlElement", "Element", "EventTarget", "Object");
class!(CanvasRenderingContext2d: Object, "Object");
class!(TextMetrics: Object, "Object");
class!(ImageData: Object, "Object");
class!(ImageBitmap: Object, "Object");

/// How large a canvas is
pub struct Sides {
    pub width: Cell<u32>,
    pub height: Cell<u32>,
}

/// Larger ones are as if they had no picture, as in a browser
const MOST: u32 = 8192;

struct Canvas {
    sides: Rc<Sides>,
    flat: RefCell<Option<CanvasRenderingContext2d>>,
    gl: RefCell<Option<WebGl2RenderingContext>>,
}

impl HtmlCanvasElement {
    pub fn blank() -> Self {
        let sides = Rc::new(Sides { width: Cell::new(300), height: Cell::new(150) });
        Self::make(Canvas { sides, flat: RefCell::default(), gl: RefCell::default() })
    }
    fn canvas(&self) -> &Canvas {
        self.native().expect("made as one")
    }
    pub fn width(&self) -> u32 {
        self.canvas().sides.width.get()
    }
    pub fn height(&self) -> u32 {
        self.canvas().sides.height.get()
    }
    pub fn set_width(&self, width: u32) {
        self.canvas().sides.width.set(width);
        self.start_again();
    }
    pub fn set_height(&self, height: u32) {
        self.canvas().sides.height.set(height);
        self.start_again();
    }
    fn start_again(&self) {
        if let Some(flat) = &*self.canvas().flat.borrow() {
            *flat.drawing().borrow_mut() = Drawing::new(&self.canvas().sides);
        }
    }
    /// Which kind it has been given, if any
    pub fn has_context(&self, kind: &str) -> bool {
        match kind {
            "2d" => self.canvas().flat.borrow().is_some(),
            _ => self.canvas().gl.borrow().is_some(),
        }
    }
    pub fn get_context(&self, kind: &str) -> Result<Option<Object>, JsValue> {
        let canvas = self.canvas();
        Ok(match kind {
            "2d" => Some(canvas.flat.borrow_mut().get_or_insert_with(|| CanvasRenderingContext2d::on(&canvas.sides)).clone().unchecked_into()),
            "webgl2" => {
                let mut gl = canvas.gl.borrow_mut();
                if gl.is_none() {
                    *gl = WebGl2RenderingContext::on(&canvas.sides, self.clone().unchecked_into());
                }
                gl.clone().map(|gl| gl.unchecked_into())
            }
            _ => None,
        })
    }
    pub fn get_context_with_context_options(&self, kind: &str, _: &JsValue) -> Result<Option<Object>, JsValue> {
        self.get_context(kind)
    }
    pub fn to_data_url(&self) -> Result<String, JsValue> {
        Err("not here".into())
    }
}

// ---- fonts

/// A font's file, and which of its fonts
pub struct Face {
    pub data: Vec<u8>,
    pub index: u32,
}
type Finder = Box<dyn Fn(&str, bool, bool) -> Option<Face>>;
type Found = HashMap<(String, bool, bool), Option<Rc<Face>>>;

thread_local! {
    static FINDER: RefCell<Option<Finder>> = const { RefCell::new(None) };
    static FOUND: RefCell<Found> = RefCell::default();
}

/// For the program: how a font is found, by its name and whether it is bold and italic
pub fn set_font_finder(finder: Finder) {
    FINDER.with(|f| *f.borrow_mut() = Some(finder));
}

#[derive(Clone)]
struct Font {
    size: f32,
    name: String,
    bold: bool,
    italic: bool,
}

impl Font {
    /// "italic bold 12px Name"
    fn read(text: &str) -> Option<Self> {
        let (before, after) = text.split_once("px")?;
        let mut words: Vec<&str> = before.split_whitespace().collect();
        let size = words.pop()?.parse::<f32>().ok().filter(|s| s.is_finite())?;
        let name = after.trim().split(',').next().unwrap_or_default().trim_matches(['"', '\'', ' ']).to_owned();
        Some(Self { size: size.clamp(0.0, 2000.0), name, bold: words.contains(&"bold"), italic: words.contains(&"italic") })
    }
    fn face(&self) -> Option<Rc<Face>> {
        let wanted = (self.name.clone(), self.bold, self.italic);
        if let Some(found) = FOUND.with(|f| f.borrow().get(&wanted).cloned()) {
            return found;
        }
        let face = FINDER.with(|f| f.borrow().as_ref().and_then(|find| find(&wanted.0, wanted.1, wanted.2))).map(Rc::new);
        FOUND.with(|f| {
            let mut found = f.borrow_mut();
            // (a movie can name as many as it likes)
            if found.len() > 64 {
                found.clear();
            }
            found.insert(wanted, face.clone());
        });
        face
    }
}

struct Outline {
    path: PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}
impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (left, top, scale) = (self.x, self.y, self.scale);
        self.path.quad_to(left + x1 * scale, top - y1 * scale, left + x * scale, top - y * scale);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (left, top, scale) = (self.x, self.y, self.scale);
        self.path.cubic_to(left + x1 * scale, top - y1 * scale, left + x2 * scale, top - y2 * scale, left + x * scale, top - y * scale);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

struct Measures {
    width: f64,
    above: f64,
    below: f64,
}

impl TextMetrics {
    fn of(&self) -> &Measures {
        self.native().expect("made as one")
    }
    pub fn width(&self) -> f64 {
        self.of().width
    }
    pub fn font_bounding_box_ascent(&self) -> f64 {
        self.of().above
    }
    pub fn font_bounding_box_descent(&self) -> f64 {
        self.of().below
    }
    pub fn actual_bounding_box_ascent(&self) -> f64 {
        self.of().above
    }
    pub fn actual_bounding_box_descent(&self) -> f64 {
        self.of().below
    }
}

// ---- pictures

struct Picture {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl ImageData {
    pub fn new_with_u8_clamped_array_and_sh(data: Clamped<&[u8]>, width: u32, height: u32) -> Result<Self, JsValue> {
        if data.0.len() as u64 != width as u64 * height as u64 * 4 || width == 0 || height == 0 {
            return Err("the picture isn't as large as it says".into());
        }
        Ok(Self::make(Picture { width, height, data: data.0.to_vec() }))
    }
    fn picture(&self) -> &Picture {
        self.native().expect("made as one")
    }
    pub fn width(&self) -> u32 {
        self.picture().width
    }
    pub fn height(&self) -> u32 {
        self.picture().height
    }
    pub fn data(&self) -> Clamped<Vec<u8>> {
        Clamped(self.picture().data.clone())
    }
}

// ---- drawing

#[derive(Clone)]
struct State {
    turn: Transform,
    fill: Color,
    line: Color,
    line_width: f32,
    alpha: f32,
    font: Font,
    top: bool,
}

struct Drawing {
    pixels: Option<Pixmap>,
    state: State,
    before: Vec<State>,
    path: PathBuilder,
    at_point: bool,
}

impl Drawing {
    fn new(sides: &Sides) -> Self {
        let (width, height) = (sides.width.get(), sides.height.get());
        let font = Font { size: 10.0, name: "sans-serif".into(), bold: false, italic: false };
        Self {
            pixels: (width <= MOST && height <= MOST).then(|| Pixmap::new(width, height)).flatten(),
            state: State { turn: Transform::identity(), fill: Color::BLACK, line: Color::BLACK, line_width: 1.0, alpha: 1.0, font, top: false },
            before: vec![],
            path: PathBuilder::new(),
            at_point: false,
        }
    }
    fn paint(&self) -> Paint<'static> {
        let mut paint = Paint::default();
        let mut color = self.state.fill;
        color.apply_opacity(self.state.alpha);
        paint.set_color(color);
        paint
    }
    fn fill(&mut self, path: &Path, rule: FillRule) {
        let (paint, turn) = (self.paint(), self.state.turn);
        if let Some(pixels) = &mut self.pixels {
            pixels.fill_path(path, &paint, rule, turn, None::<&Mask>);
        }
    }
}

/// A colour as CSS writes it: a few names, #rgb, #rrggbb, rgb() and rgba()
fn color(text: &str) -> Option<Color> {
    let text = text.trim().to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix('#').filter(|h| h.is_ascii()) {
        let one = |at: usize, long: usize| u8::from_str_radix(hex.get(at * long..(at + 1) * long)?, 16).ok().map(|n| if long == 1 { n * 17 } else { n });
        let long = if hex.len() == 3 { 1 } else { 2 };
        return Some(Color::from_rgba8(one(0, long)?, one(1, long)?, one(2, long)?, if hex.len() == 8 { one(3, 2)? } else { 255 }));
    }
    if let Some((_, inside)) = text.split_once('(').filter(|(name, _)| name.starts_with("rgb")) {
        let numbers: Vec<f32> = inside.trim_end_matches(')').split(',').filter_map(|n| n.trim().parse().ok()).collect();
        let part = |at: usize| Some((numbers.get(at)? / 255.0).clamp(0.0, 1.0));
        return Color::from_rgba(part(0)?, part(1)?, part(2)?, numbers.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0));
    }
    Some(match text.as_str() {
        "black" => Color::BLACK,
        "white" => Color::WHITE,
        "transparent" => Color::TRANSPARENT,
        "red" => Color::from_rgba8(255, 0, 0, 255),
        "green" => Color::from_rgba8(0, 128, 0, 255),
        "blue" => Color::from_rgba8(0, 0, 255, 255),
        _ => return None,
    })
}

impl CanvasRenderingContext2d {
    fn on(sides: &Rc<Sides>) -> Self {
        let drawing = Rc::new(RefCell::new(Drawing::new(sides)));
        let context = Self::make(drawing.clone());
        // (it is asked for by its name too)
        let fill = Function::native(move |given| {
            let rule = if given.first().is_some_and(|r| *r == *"evenodd") { FillRule::EvenOdd } else { FillRule::Winding };
            let mut drawing = drawing.borrow_mut();
            if let Some(path) = drawing.path.clone().finish() {
                drawing.fill(&path, rule);
            }
            JsValue::UNDEFINED
        });
        context.set_property("fill", fill.into());
        context
    }
    fn drawing(&self) -> &RefCell<Drawing> {
        self.native::<Rc<RefCell<Drawing>>>().expect("made as one")
    }

    pub fn save(&self) {
        let mut drawing = self.drawing().borrow_mut();
        let state = drawing.state.clone();
        if drawing.before.len() < 1024 {
            drawing.before.push(state);
        }
    }
    pub fn restore(&self) {
        let mut drawing = self.drawing().borrow_mut();
        if let Some(state) = drawing.before.pop() {
            drawing.state = state;
        }
    }
    pub fn scale(&self, x: f64, y: f64) -> Result<(), JsValue> {
        let state = &mut self.drawing().borrow_mut().state;
        state.turn = state.turn.pre_scale(x as f32, y as f32);
        Ok(())
    }
    pub fn translate(&self, x: f64, y: f64) -> Result<(), JsValue> {
        let state = &mut self.drawing().borrow_mut().state;
        state.turn = state.turn.pre_translate(x as f32, y as f32);
        Ok(())
    }
    pub fn set_fill_style_str(&self, text: &str) {
        if let Some(color) = color(text) {
            self.drawing().borrow_mut().state.fill = color;
        }
    }
    pub fn set_fill_style(&self, name: &JsValue) {
        self.set_fill_style_str(&name.text());
    }
    pub fn set_stroke_style_str(&self, text: &str) {
        if let Some(color) = color(text) {
            self.drawing().borrow_mut().state.line = color;
        }
    }
    pub fn set_line_width(&self, width: f64) {
        self.drawing().borrow_mut().state.line_width = width as f32;
    }
    pub fn set_global_alpha(&self, alpha: f64) {
        self.drawing().borrow_mut().state.alpha = alpha.clamp(0.0, 1.0) as f32;
    }
    pub fn set_image_smoothing_enabled(&self, _: bool) {}
    pub fn set_font(&self, text: &str) {
        if let Some(font) = Font::read(text) {
            self.drawing().borrow_mut().state.font = font;
        }
    }
    pub fn set_text_baseline(&self, name: &str) {
        self.drawing().borrow_mut().state.top = matches!(name, "top" | "hanging");
    }

    fn rect(&self, x: f64, y: f64, width: f64, height: f64) -> Option<Rect> {
        let (x0, x1) = (x.min(x + width) as f32, x.max(x + width) as f32);
        let (y0, y1) = (y.min(y + height) as f32, y.max(y + height) as f32);
        Rect::from_ltrb(x0, y0, x1, y1)
    }
    pub fn fill_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        let mut drawing = self.drawing().borrow_mut();
        let (paint, turn) = (drawing.paint(), drawing.state.turn);
        if let (Some(rect), Some(pixels)) = (self.rect(x, y, width, height), &mut drawing.pixels) {
            pixels.fill_rect(rect, &paint, turn, None);
        }
    }
    pub fn clear_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        let mut drawing = self.drawing().borrow_mut();
        let turn = drawing.state.turn;
        let paint = Paint { blend_mode: tiny_skia::BlendMode::Clear, ..Paint::default() };
        if let (Some(rect), Some(pixels)) = (self.rect(x, y, width, height), &mut drawing.pixels) {
            pixels.fill_rect(rect, &paint, turn, None);
        }
    }

    pub fn begin_path(&self) {
        let mut drawing = self.drawing().borrow_mut();
        drawing.path = PathBuilder::new();
        drawing.at_point = false;
    }
    pub fn close_path(&self) {
        let mut drawing = self.drawing().borrow_mut();
        if drawing.at_point {
            drawing.path.close();
        }
    }
    pub fn move_to(&self, x: f64, y: f64) {
        let mut drawing = self.drawing().borrow_mut();
        drawing.path.move_to(x as f32, y as f32);
        drawing.at_point = true;
    }
    pub fn line_to(&self, x: f64, y: f64) {
        let mut drawing = self.drawing().borrow_mut();
        if drawing.at_point { drawing.path.line_to(x as f32, y as f32) } else { drawing.path.move_to(x as f32, y as f32) }
        drawing.at_point = true;
    }
    pub fn bezier_curve_to(&self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) {
        let mut drawing = self.drawing().borrow_mut();
        if !drawing.at_point {
            drawing.path.move_to(x1 as f32, y1 as f32);
        }
        drawing.path.cubic_to(x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32);
        drawing.at_point = true;
    }
    pub fn stroke(&self) {
        let mut drawing = self.drawing().borrow_mut();
        let (color, width, turn) = (drawing.state.line, drawing.state.line_width, drawing.state.turn);
        if let (Some(path), Some(pixels)) = (drawing.path.clone().finish(), &mut drawing.pixels) {
            let mut paint = Paint::default();
            paint.set_color(color);
            pixels.stroke_path(&path, &paint, &tiny_skia::Stroke { width, ..Default::default() }, turn, None);
        }
    }
    pub fn fill(&self) {
        let _ = Function::unchecked_from_js(self.property("fill")).call(&[]);
    }

    /// Goes through a text letter by letter: where each is, and its width
    fn letters(font: &Font, text: &str, mut with: impl FnMut(&ttf_parser::Face, ttf_parser::GlyphId, f32, f32)) -> Measures {
        let Some(file) = font.face() else {
            return Measures { width: text.chars().count() as f64 * font.size as f64 / 2.0, above: font.size as f64 * 0.8, below: font.size as f64 * 0.2 };
        };
        let Ok(face) = ttf_parser::Face::parse(&file.data, file.index) else { return Measures { width: 0.0, above: 0.0, below: 0.0 } };
        let scale = font.size / face.units_per_em().max(1) as f32;
        let mut x = 0.0;
        for letter in text.chars() {
            let glyph = face.glyph_index(if letter == '\t' { ' ' } else { letter }).unwrap_or(ttf_parser::GlyphId(0));
            with(&face, glyph, x, scale);
            x += face.glyph_hor_advance(glyph).unwrap_or(0) as f32 * scale;
        }
        Measures { width: x as f64, above: (face.ascender() as f32 * scale) as f64, below: (-face.descender() as f32 * scale) as f64 }
    }
    pub fn measure_text(&self, text: &str) -> Result<TextMetrics, JsValue> {
        let font = self.drawing().borrow().state.font.clone();
        Ok(TextMetrics::make(Self::letters(&font, text, |_, _, _, _| {})))
    }
    pub fn fill_text(&self, text: &str, x: f64, y: f64) -> Result<(), JsValue> {
        let mut drawing = self.drawing().borrow_mut();
        let (font, top) = (drawing.state.font.clone(), drawing.state.top);
        let mut outline = Outline { path: PathBuilder::new(), x: 0.0, y: 0.0, scale: 1.0 };
        Self::letters(&font, text, |face, glyph, along, scale| {
            let (above, below) = (face.ascender() as f32, -face.descender() as f32);
            // The top of the square a letter is drawn in, which the line's height is more than
            let down = if top { font.size * above / (above + below).max(1.0) } else { 0.0 };
            (outline.x, outline.y, outline.scale) = (x as f32 + along, y as f32 + down, scale);
            face.outline_glyph(glyph, &mut outline);
        });
        if let Some(path) = outline.path.finish() {
            drawing.fill(&path, FillRule::Winding);
        }
        Ok(())
    }

    pub fn get_image_data(&self, x: f64, y: f64, width: f64, height: f64) -> Result<ImageData, JsValue> {
        let (left, top, width, height) = (x as i64, y as i64, width as i64, height as i64);
        if !(1..=MOST as i64).contains(&width) || !(1..=MOST as i64).contains(&height) {
            return Err("no such part".into());
        }
        let mut data = vec![0; (width * height * 4) as usize];
        if let Some(pixels) = &self.drawing().borrow().pixels {
            for (at, to) in data.chunks_exact_mut(4).enumerate() {
                let (x, y) = (left.saturating_add(at as i64 % width), top.saturating_add(at as i64 / width));
                if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
                    && let Some(pixel) = pixels.pixel(x, y)
                {
                    let c = pixel.demultiply();
                    to.copy_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
                }
            }
        }
        Ok(ImageData::make(Picture { width: width as u32, height: height as u32, data }))
    }
    pub fn put_image_data(&self, image: &ImageData, x: f64, y: f64) -> Result<(), JsValue> {
        let picture = image.picture();
        if let Some(pixels) = &mut self.drawing().borrow_mut().pixels {
            let (width, height) = (pixels.width() as i64, pixels.height() as i64);
            for (at, from) in picture.data.chunks_exact(4).enumerate() {
                let (x, y) = (x as i64 + at as i64 % picture.width as i64, y as i64 + at as i64 / picture.width as i64);
                if (0..width).contains(&x) && (0..height).contains(&y) {
                    pixels.pixels_mut()[(y * width + x) as usize] = tiny_skia::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply();
                }
            }
        }
        Ok(())
    }
    pub fn draw_image_with_image_bitmap(&self, _: &ImageBitmap, _: f64, _: f64) -> Result<(), JsValue> {
        Err("no such picture".into())
    }
    pub fn canvas(&self) -> Option<HtmlCanvasElement> {
        None
    }
}
