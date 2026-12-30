//! Draws a strip with Windows' own compositor (Windows.UI.Composition).
//!
//! Every node of a scene becomes a visual that the compositor keeps. Moving and growing only
//! sets places and sizes; pictures and text are drawn once, with Direct2D, and again only when
//! they change. At rest nothing runs here at all. The blur behind glass is Windows' own host
//! backdrop, cut to a rounded shape of any radius.
//!
//! One thing moves by itself: the colours of a tile that turns. The compositor does that, with
//! no code of ours in any frame, and only while the tile is in view.

use super::ink;
use super::pixels::{cassette, grain, halo, Pixels};
use super::scene::{turned, Node, Plate, What, TURN_FROM};
use super::bin;
use super::sharp::{self, resized};
use super::squircle::{self, Step};
use crate::colour::{Colour, Fill};
use std::collections::HashMap;
use std::sync::Arc;
use windows::core::{implement, Interface, Ref, Result, HSTRING};
use windows::Graphics::IGeometrySource2D;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Win32::Foundation::{E_NOTIMPL, HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Graphics::Direct2D::{IGeometrySource2DInterop, IGeometrySource2DInterop_Impl};
use windows::System::DispatcherQueueController;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

const FONT: &str = "Segoe UI Variable Text";
/// Windows' own signs: the font of Windows 11, and that of Windows 10, which has the same ones.
const SIGNS: [&str; 2] = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];
/// How much of an icon's size a sign takes.
const SIGN: f32 = 0.56;
/// A sign that grows is drawn anew only every so many pixels, and is scaled in between.
const SIGN_STEP: u32 = 16;

fn colour(c: Colour) -> Color {
    let [r, g, b, a] = c.0;
    Color { A: a, R: r, G: g, B: b }
}

/// Windows' text and picture drawing, and the compositor. One for all strips, on one thread.
pub struct Painter {
    compositor: Compositor,
    device: CompositionGraphicsDevice,
    /// What it draws with, to ask whether that is still there.
    under: ID3D11Device,
    text: IDWriteFactory,
    /// Makes the outlines of squircles. They need no graphics card, so it outlives one.
    shapes: ID2D1Factory,
    /// By their size, and whether they are for signs.
    formats: HashMap<(u32, bool), IDWriteTextFormat>,
    signs: Option<&'static str>,
    pictures: HashMap<String, Arc<Pixels>>,
    /// The same as the compositor has them, each at the sizes it was shown at.
    drawn: HashMap<String, Vec<((u32, u32), CompositionDrawingSurface)>>,
    /// The bin as it was drawn last: its parts are asked for one after the other.
    bin: Option<bin::Drawing>,
    /// Goes up with every change of a picture, so visuals know theirs is old.
    versions: HashMap<String, u64>,
    // Last, as the compositor needs it until the end.
    _queue: DispatcherQueueController,
}

fn d3d(kind: D3D_DRIVER_TYPE, more: D3D11_CREATE_DEVICE_FLAG) -> Result<ID3D11Device> {
    let mut device = None;
    unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | more, None, D3D11_SDK_VERSION, Some(&mut device), None, None)? };
    device.ok_or_else(windows::core::Error::empty)
}

fn choose() -> Result<ID3D11Device> {
    let none = D3D11_CREATE_DEVICE_FLAG::default();
    #[cfg(test)]
    match std::env::var("DOCK_GPU").as_deref() {
        Ok("software") => return d3d(D3D_DRIVER_TYPE_WARP, none),
        Ok("quiet") => return d3d(D3D_DRIVER_TYPE_HARDWARE, windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS),
        _ => {}
    }
    d3d(D3D_DRIVER_TYPE_HARDWARE, none).or_else(|_| d3d(D3D_DRIVER_TYPE_WARP, none))
}

fn d2d() -> Result<(ID3D11Device, ID2D1Device)> {
    // Without a graphics card that will do, Windows draws in software.
    let device = choose()?;
    let on_it = unsafe { D2D1CreateDevice(&device.cast::<IDXGIDevice>()?, None)? };
    Ok((device, on_it))
}

impl Painter {
    /// For the thread that runs the strips' windows. It has to read its messages.
    pub fn new() -> Result<Painter> {
        super::shell::keep_com()?;
        let options = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let queue = unsafe { CreateDispatcherQueueController(options)? };
        let compositor = Compositor::new()?;
        let (under, drawing) = d2d()?;
        let device = unsafe { compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&drawing)? };
        let text = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        // The compositor reads an outline on a thread of its own.
        let shapes = unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        Ok(Painter { compositor, device, under, text, shapes, formats: HashMap::new(), signs: None, pictures: HashMap::new(), drawn: HashMap::new(), bin: None, versions: HashMap::new(), _queue: queue })
    }

    /// Whether the graphics device was taken away, as when the driver restarts.
    pub fn lost(&self) -> bool {
        #[cfg(test)]
        if super::host::tests::device_gone() {
            return true;
        }
        unsafe { self.under.GetDeviceRemovedReason() }.is_err()
    }

    /// After the graphics driver restarted or was updated everything drawn is lost. True means a
    /// new device was made, and every canvas has to be drawn again.
    pub fn renew(&mut self) -> Result<()> {
        let (under, drawing) = d2d()?;
        unsafe { self.device.cast::<windows::Win32::System::WinRT::Composition::ICompositionGraphicsDeviceInterop>()?.SetRenderingDevice(&drawing) }?;
        self.under = under;
        self.drawn.clear();
        self.versions.values_mut().for_each(|v| *v += 1);
        Ok(())
    }

    /// Lets go of the pictures nobody wants any more.
    pub fn keep_pictures(&mut self, wanted: impl Fn(&str) -> bool) {
        self.pictures.retain(|name, _| wanted(name));
        self.drawn.retain(|name, _| wanted(name));
    }

    pub fn set_picture(&mut self, name: &str, p: Pixels) {
        if self.pictures.get(name).is_some_and(|old| **old == p) {
            return;
        }
        self.pictures.insert(name.into(), Arc::new(p));
        self.drawn.remove(name);
        *self.versions.entry(name.into()).or_default() += 1;
    }

    /// A picture that is there now.
    pub fn pixels(&self, name: &str) -> Option<Arc<Pixels>> {
        self.pictures.get(name).cloned()
    }

    fn sign_font(&mut self) -> &'static str {
        *self.signs.get_or_insert_with(|| {
            let there = |name: &str| unsafe {
                let mut all = None;
                self.text.GetSystemFontCollection(&mut all, false).ok()?;
                let (mut n, mut found) = (0, windows::core::BOOL(0));
                all?.FindFamilyName(&HSTRING::from(name), &mut n, &mut found).ok()?;
                found.as_bool().then_some(())
            };
            SIGNS.into_iter().find(|name| there(name).is_some()).unwrap_or(SIGNS[0])
        })
    }

    fn format(&mut self, size: f32, sign: bool) -> Result<IDWriteTextFormat> {
        // To a quarter of a pixel, so there are never many.
        let px = (size * 4.0).round() as u32;
        let key = (px, sign);
        if let Some(f) = self.formats.get(&key) {
            return Ok(f.clone());
        }
        let font = if sign { self.sign_font() } else { FONT };
        let f = unsafe {
            let f = self.text.CreateTextFormat(&HSTRING::from(font), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, px as f32 / 4.0, &HSTRING::from(""))?;
            f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f
        };
        self.formats.insert(key, f.clone());
        Ok(f)
    }

    /// How wide and high lines of text are.
    pub fn measure(&mut self, lines: &[String], size: f32) -> (f32, f32) {
        let whole: Vec<u16> = lines.join("\n").encode_utf16().collect();
        let sized = self.format(size, false).and_then(|f| unsafe {
            let layout = self.text.CreateTextLayout(&whole, &f, 4096.0, 4096.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Ok((m.widthIncludingTrailingWhitespace.ceil(), m.height.ceil()))
        });
        // A guess is better than a clock that is missing.
        sized.unwrap_or((lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * size * 0.6, lines.len() as f32 * size * 1.4))
    }

    /// A surface with something drawn on it.
    fn surface(&self, width: u32, height: u32, draw: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<CompositionDrawingSurface> {
        let size = windows::Foundation::Size { Width: width.max(1) as f32, Height: height.max(1) as f32 };
        let surface = self.device.CreateDrawingSurface(size, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut at = POINT::default();
        unsafe {
            let context: ID2D1DeviceContext = interop.BeginDraw(None, &mut at)?;
            context.SetDpi(96.0, 96.0);
            context.SetTransform(&windows_numerics::Matrix3x2::translation(at.x as f32, at.y as f32));
            context.Clear(Some(&D2D1_COLOR_F::default()));
            let done = draw(&context);
            interop.EndDraw()?;
            done?;
        }
        Ok(surface)
    }

    fn picture(&self, p: &Pixels) -> Result<CompositionDrawingSurface> {
        self.surface(p.width, p.height, |context| unsafe {
            let about = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let bitmap = context.CreateBitmap(D2D_SIZE_U { width: p.width, height: p.height }, Some(p.data.as_ptr().cast()), p.width * 4, &about)?;
            context.DrawBitmap(&bitmap, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            Ok(())
        })
    }

    /// A picture of the store at the very size it is drawn at. The compositor only looks at four
    /// points for each one it shows, so a picture it has to make much smaller gets rough edges.
    /// Each size is made once: an icon that grows and shrinks again finds its own.
    fn picture_at(&mut self, name: &str, size: (u32, u32)) -> Result<Option<CompositionDrawingSurface>> {
        // More than an icon on its way takes. The oldest goes first.
        const SIZES: usize = 32;
        if let Some(there) = self.drawn.get(name).and_then(|all| all.iter().find(|d| d.0 == size)) {
            return Ok(Some(there.1.clone()));
        }
        let made = if let Some((part, full)) = bin::part_of(name) {
            // The bin is not scaled but drawn at each size, with as much on it as there is room for.
            let side = size.0.max(size.1);
            let drawing = self.bin.take().filter(|b| (b.side, b.full) == (side, full)).unwrap_or_else(|| bin::draw(side, full));
            // Known from here on, so that it is drawn again when the graphics device was lost.
            self.versions.entry(name.into()).or_default();
            let of_it = drawing.picture(part);
            self.bin = Some(drawing);
            self.picture(&of_it)?
        } else {
            let Some(p) = self.pictures.get(name) else { return Ok(None) };
            self.picture(&resized(p, size.0, size.1))?
        };
        let all = self.drawn.entry(name.into()).or_default();
        if all.len() >= SIZES {
            all.remove(0);
        }
        all.push((size, made.clone()));
        Ok(Some(made))
    }

    /// A tile laid side by side over a whole surface.
    fn tiled(&self, tile: &Pixels, width: u32, height: u32) -> Result<CompositionDrawingSurface> {
        self.surface(width, height, |context| unsafe {
            let about = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let bitmap = context.CreateBitmap(D2D_SIZE_U { width: tile.width, height: tile.height }, Some(tile.data.as_ptr().cast()), tile.width * 4, &about)?;
            let how = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_WRAP, extendModeY: D2D1_EXTEND_MODE_WRAP, interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
            let brush = context.CreateBitmapBrush(&bitmap, Some(&how), None)?;
            let target: ID2D1RenderTarget = context.cast()?;
            target.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: width as f32, bottom: height as f32 }, &brush);
            Ok(())
        })
    }

    fn words(&mut self, lines: &[String], size: f32, ink: [u8; 3], shade: bool, width: u32, height: u32) -> Result<CompositionDrawingSurface> {
        let format = self.format(size, false)?;
        let shade = shade.then(|| {
            let room = self.measure(lines, size);
            ink::shade(width, height, room, size * 0.6, ink)
        });
        self.letters(&lines.join("\n"), &format, ink, shade, width, height)
    }

    /// A sign in the middle of a square. It is drawn once at `side` and scaled from there.
    fn sign(&mut self, sign: char, ink: [u8; 3], shade: bool, side: u32) -> Result<CompositionDrawingSurface> {
        let size = side as f32 * SIGN;
        let format = self.format(size, true)?;
        let shade = shade.then(|| ink::shade(side, side, (size * 0.7, size * 0.7), size * 0.4, ink));
        self.letters(&sign.to_string(), &format, ink, shade, side, side)
    }

    fn letters(&self, text: &str, format: &IDWriteTextFormat, ink: [u8; 3], shade: Option<Pixels>, width: u32, height: u32) -> Result<CompositionDrawingSurface> {
        let whole: Vec<u16> = text.encode_utf16().collect();
        let c = |v: u8| v as f32 / 255.0;
        self.surface(width, height, |context| unsafe {
            if let Some(p) = &shade {
                let about = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
                let bitmap = context.CreateBitmap(D2D_SIZE_U { width: p.width, height: p.height }, Some(p.data.as_ptr().cast()), p.width * 4, &about)?;
                context.DrawBitmap(&bitmap, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            }
            // Smooth without colour: what is behind is not known here.
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = context.CreateSolidColorBrush(&D2D1_COLOR_F { r: c(ink[0]), g: c(ink[1]), b: c(ink[2]), a: 1.0 }, None)?;
            let area = D2D_RECT_F { left: 0.0, top: 0.0, right: width as f32, bottom: height as f32 };
            let target: ID2D1RenderTarget = context.cast()?;
            target.DrawText(&whole, format, &area, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            Ok(())
        })
    }

    fn brush(&self, f: &Fill, size: Vector2) -> Result<CompositionBrush> {
        match f {
            Fill::Plain(c) => self.compositor.CreateColorBrushWithColor(colour(*c))?.cast(),
            Fill::Gradient { angle, stops } => {
                let b = self.compositor.CreateLinearGradientBrush()?;
                b.SetMappingMode(CompositionMappingMode::Absolute)?;
                for s in stops {
                    b.ColorStops()?.Append(&self.compositor.CreateColorGradientStopWithOffsetAndColor(s.at as f32 / 100.0, colour(s.colour))?)?;
                }
                let (from, to) = ends(*angle, size.X, size.Y);
                b.SetStartPoint(Vector2 { X: from.0, Y: from.1 })?;
                b.SetEndPoint(Vector2 { X: to.0, Y: to.1 })?;
                b.cast()
            }
        }
    }

    fn sprite(&self, brush: &impl Interface, size: Vector2) -> Result<SpriteVisual> {
        let v = self.compositor.CreateSpriteVisual()?;
        v.SetBrush(&brush.cast::<CompositionBrush>()?)?;
        v.SetSize(size)?;
        Ok(v)
    }

    /// A soft edge that keeps its corners while it is stretched.
    fn soft(&self, size: f32, radius: f32, c: Colour) -> Result<(SpriteVisual, f32)> {
        let h = halo(size, radius, c);
        let picture = self.compositor.CreateSurfaceBrushWithSurface(&self.picture(&h.pixels)?)?;
        picture.SetStretch(CompositionStretch::Fill)?;
        let nine = self.compositor.CreateNineGridBrush()?;
        let i = h.inset as f32;
        nine.SetInsetsWithValues(i, i, i, i)?;
        nine.SetIsCenterHollow(true)?;
        nine.SetSource(&picture)?;
        Ok((self.sprite(&nine, Vector2::default())?, h.out as f32))
    }

    fn plate(&self, p: &Plate) -> Result<PlateView> {
        let root = self.compositor.CreateContainerVisual()?;
        let all = root.Children()?;
        let mut soft = Vec::new();
        let frame = p.cassette.map(cassette);
        // Its steps are about as round as this.
        let radius = p.cassette.map_or(p.radius, |unit| unit as f32 * 3.0);
        // The shadow lies a quarter of its size lower; the glow is even all round.
        for (size, fill, drop) in [(p.shadow, &p.shadow_colour, 0.25), (p.glow, &p.glow_colour, 0.0)] {
            if size > 0.0 {
                let (v, out) = self.soft(size, radius, fill.at(0, 0, (1, 1)))?;
                all.InsertAtTop(&v)?;
                soft.push((v, out, size * drop));
            }
        }
        // Cut to the rounded shape together.
        let body = self.compositor.CreateContainerVisual()?;
        let eased = p.squircle && frame.is_none();
        let shape = self.shape(eased)?;
        body.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&shape.geometry()?)?)?;
        let mut layers = Vec::new();
        if p.glass {
            layers.push(self.sprite(&self.compositor.CreateHostBackdropBrush()?, Vector2::default())?);
        }
        let back = self.sprite(&self.brush(&p.back, Vector2::default())?, Vector2::default())?;
        layers.push(back.clone());
        // Not there yet: the background alone, and the plate is made anew when its picture comes.
        if let Some(own) = p.picture.as_ref().and_then(|name| self.pictures.get(name)) {
            let brush = self.compositor.CreateSurfaceBrushWithSurface(&self.picture(own)?)?;
            brush.SetStretch(CompositionStretch::UniformToFill)?;
            layers.push(self.sprite(&brush, Vector2::default())?);
        }
        let noise = if p.noise > 0 { Some((self.compositor.CreateSpriteVisual()?, (0, 0))) } else { None };
        layers.extend(noise.iter().map(|n| n.0.clone()));
        for v in &layers {
            body.Children()?.InsertAtTop(v)?;
        }
        all.InsertAtTop(&body)?;
        let housing = match &frame {
            Some(f) => {
                let nine = self.compositor.CreateNineGridBrush()?;
                let i = f.inset as f32;
                nine.SetInsetsWithValues(i, i, i, i)?;
                nine.SetIsCenterHollow(true)?;
                nine.SetSource(&self.compositor.CreateSurfaceBrushWithSurface(&self.picture(&f.pixels)?)?)?;
                let v = self.sprite(&nine, Vector2::default())?;
                all.InsertAtTop(&v)?;
                Some((v, f.under as f32))
            }
            None => None,
        };
        let border = if p.border > 0.0 && housing.is_none() {
            let line = self.shape(eased)?;
            let sprite = self.compositor.CreateSpriteShapeWithGeometry(&line.geometry()?)?;
            sprite.SetStrokeThickness(p.border)?;
            let view = self.compositor.CreateShapeVisual()?;
            view.Shapes()?.Append(&sprite)?;
            all.InsertAtTop(&view)?;
            Some((view, line, sprite))
        } else {
            None
        };
        Ok(PlateView { root, body, shape, layers, back, noise, housing, soft, border, size: Vector2::default() })
    }

    /// A rounded tile with a colour in each corner. Two blends lie on each other: one from the
    /// top left to the bottom right, and one between the other two corners that is clear in its
    /// middle. With `turn_ms` the compositor takes the colours round the corners, for ever.
    /// A `shaped` one is not a tile: it is only seen where the picture given to `wear` is solid.
    fn tile(&self, corners: &[[u8; 3]; 4], turn_ms: u32, shaped: bool) -> Result<TileView> {
        let root = self.compositor.CreateContainerVisual()?;
        let clip = if shaped { None } else { Some(self.compositor.CreateRoundedRectangleGeometry()?) };
        if let Some(clip) = &clip {
            root.SetClip(&self.compositor.CreateGeometricClipWithGeometry(clip)?)?;
        }
        let inset = |v: f32| if shaped { v * (1.0 - 2.0 * TURN_FROM) + TURN_FROM } else { v };
        // Where along its blend, which corner, and how solid.
        let blends: [(&[(f32, usize, u8)], (f32, f32), (f32, f32)); 2] = [(&[(0.0, 0, 255), (1.0, 2, 255)], (0.0, 0.0), (1.0, 1.0)), (&[(0.0, 1, 255), (0.5, 1, 0), (0.5, 3, 0), (1.0, 3, 255)], (1.0, 0.0), (0.0, 1.0))];
        let (mut layers, mut masks) = (Vec::new(), Vec::new());
        for (stops, from, to) in blends {
            let brush = self.compositor.CreateLinearGradientBrush()?;
            brush.SetMappingMode(CompositionMappingMode::Relative)?;
            brush.SetStartPoint(Vector2 { X: inset(from.0), Y: inset(from.1) })?;
            brush.SetEndPoint(Vector2 { X: inset(to.0), Y: inset(to.1) })?;
            for (at, corner, alpha) in stops {
                let after = |quarters: usize| {
                    let [r, g, b] = turned(corners, *corner, quarters);
                    Color { A: *alpha, R: r, G: g, B: b }
                };
                let stop = self.compositor.CreateColorGradientStopWithOffsetAndColor(*at, after(0))?;
                if turn_ms > 0 {
                    let round = self.compositor.CreateColorKeyFrameAnimation()?;
                    let even = self.compositor.CreateLinearEasingFunction()?;
                    for quarters in 0..=4 {
                        round.InsertKeyFrameWithEasingFunction(quarters as f32 / 4.0, after(quarters), &even)?;
                    }
                    round.SetDuration(windows::Foundation::TimeSpan { Duration: turn_ms as i64 * 10_000 })?;
                    round.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                    stop.StartAnimation(&HSTRING::from("Color"), &round)?;
                }
                brush.ColorStops()?.Append(&stop)?;
            }
            let layer = if shaped {
                let mask = self.compositor.CreateMaskBrush()?;
                mask.SetSource(&brush)?;
                let layer = self.sprite(&mask, Vector2::default())?;
                masks.push(mask);
                layer
            } else {
                self.sprite(&brush, Vector2::default())?
            };
            root.Children()?.InsertAtTop(&layer)?;
            layers.push(layer);
        }
        Ok(TileView { root, clip, layers, masks })
    }

    fn shape(&self, eased: bool) -> Result<Shape> {
        Ok(if eased { Shape::Eased(self.compositor.CreatePathGeometry()?) } else { Shape::Round(self.compositor.CreateRoundedRectangleGeometry()?) })
    }

    /// The outline of a squircle as the compositor takes it. `at` is its top left corner.
    fn eased(&self, at: f32, size: Vector2, radius: f32) -> Result<CompositionPath> {
        let outline = squircle::outline(size.X, size.Y, radius);
        let point = |p: squircle::Point| Vector2 { X: p.0 + at, Y: p.1 + at };
        let path = unsafe {
            let path = self.shapes.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(point(outline.start), D2D1_FIGURE_BEGIN_FILLED);
            for step in outline.steps {
                match step {
                    Step::Line(to) => sink.AddLine(point(to)),
                    Step::Curve(a, b, to) => sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: point(a), point2: point(b), point3: point(to) }),
                }
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            path
        };
        let source: IGeometrySource2D = Outline(path.cast()?).into();
        CompositionPath::Create(&source)
    }
}

/// Hands a Direct2D shape to the compositor, which only asks for it this way.
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct Outline(ID2D1Geometry);

impl windows::Graphics::IGeometrySource2D_Impl for Outline_Impl {}

impl IGeometrySource2DInterop_Impl for Outline_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        Ok(self.0.clone())
    }

    fn TryGetGeometryUsingFactory(&self, _: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
        Err(E_NOTIMPL.into())
    }
}

/// What a plate is cut to, and what its border runs along.
enum Shape {
    Round(CompositionRoundedRectangleGeometry),
    /// A squircle. Its outline is made anew for every size.
    Eased(CompositionPathGeometry),
}

impl Shape {
    fn geometry(&self) -> Result<CompositionGeometry> {
        match self {
            Shape::Round(g) => g.cast(),
            Shape::Eased(g) => g.cast(),
        }
    }

    /// `at` is how far in from the top left it lies, the same both ways.
    fn fit(&self, painter: &Painter, at: f32, size: Vector2, radius: f32) -> Result<()> {
        match self {
            Shape::Round(g) => {
                g.SetOffset(Vector2 { X: at, Y: at })?;
                g.SetSize(size)?;
                g.SetCornerRadius(Vector2 { X: radius, Y: radius })
            }
            Shape::Eased(g) => g.SetPath(&painter.eased(at, size, radius)?),
        }
    }
}

/// Where a gradient begins and ends on a piece of this size, as CSS has it: 0 degrees goes up and
/// the corners get the first and the last colour.
fn ends(angle: u16, w: f32, h: f32) -> ((f32, f32), (f32, f32)) {
    let (sin, cos) = (angle as f32).to_radians().sin_cos();
    let half = ((w * sin).abs() + (h * cos).abs()) / 2.0;
    let (x, y) = (sin * half, -cos * half);
    ((w / 2.0 - x, h / 2.0 - y), (w / 2.0 + x, h / 2.0 + y))
}

struct PlateView {
    root: ContainerVisual,
    body: ContainerVisual,
    shape: Shape,
    layers: Vec<SpriteVisual>,
    back: SpriteVisual,
    /// The grain, and how large it was drawn.
    noise: Option<(SpriteVisual, (u32, u32))>,
    /// The cassette's frame, and how far in the background begins under it.
    housing: Option<(SpriteVisual, f32)>,
    /// With how far each reaches out and how much lower it lies.
    soft: Vec<(SpriteVisual, f32, f32)>,
    border: Option<(ShapeVisual, Shape, CompositionSpriteShape)>,
    size: Vector2,
}

impl PlateView {
    fn fit(&mut self, painter: &Painter, p: &Plate, size: Vector2) -> Result<()> {
        if self.size == size {
            return Ok(());
        }
        self.size = size;
        let radius = if self.housing.is_some() { 0.0 } else { p.radius.min(size.X / 2.0).min(size.Y / 2.0) };
        let under = self.housing.as_ref().map_or(0.0, |h| h.1.min(size.X / 2.0).min(size.Y / 2.0));
        let within = Vector2 { X: size.X - under * 2.0, Y: size.Y - under * 2.0 };
        if let Some((v, _)) = &self.housing {
            v.SetSize(size)?;
        }
        self.body.SetOffset(Vector3 { X: under, Y: under, Z: 0.0 })?;
        self.body.SetSize(within)?;
        // A squircle fits its own corners to a short side, and wants the radius as it was asked.
        let eased = matches!(self.shape, Shape::Eased(_));
        self.shape.fit(painter, 0.0, within, if eased { p.radius } else { radius })?;
        for v in &self.layers {
            v.SetSize(within)?;
        }
        if let Some((v, drawn)) = &mut self.noise {
            // Grain is never stretched. It is drawn larger than needed, so a group that grows
            // under the pointer does not draw it anew in every frame.
            const STEP: u32 = 256;
            let need = |len: f32, had: u32| (len.ceil().max(1.0) as u32).div_ceil(STEP).max(had / STEP) * STEP;
            let now = (need(within.X, drawn.0), need(within.Y, drawn.1));
            if now != *drawn {
                let brush = painter.compositor.CreateSurfaceBrushWithSurface(&painter.tiled(&grain(p.noise), now.0, now.1)?)?;
                brush.SetStretch(CompositionStretch::None)?;
                brush.SetHorizontalAlignmentRatio(0.0)?;
                brush.SetVerticalAlignmentRatio(0.0)?;
                v.SetBrush(&brush)?;
                *drawn = now;
            }
        }
        if matches!(p.back, Fill::Gradient { .. }) {
            self.back.SetBrush(&painter.brush(&p.back, within)?)?;
        }
        for (v, out, lower) in &self.soft {
            v.SetSize(Vector2 { X: size.X + out * 2.0, Y: size.Y + out * 2.0 })?;
            v.SetOffset(Vector3 { X: -out, Y: -out + lower, Z: 0.0 })?;
        }
        if let Some((view, line, sprite)) = &self.border {
            // The line is drawn on both sides of its path, so the path lies half its width in.
            let half = p.border / 2.0;
            view.SetSize(size)?;
            let r = (if eased { squircle::fitted(size.X, size.Y, p.radius) } else { radius } - half).max(0.0);
            line.fit(painter, half, Vector2 { X: (size.X - p.border).max(0.0), Y: (size.Y - p.border).max(0.0) }, r)?;
            sprite.SetStrokeBrush(&painter.brush(&p.border_colour, size)?)?;
        }
        Ok(())
    }
}

/// A tile with a colour in each corner.
struct TileView {
    root: ContainerVisual,
    clip: Option<CompositionRoundedRectangleGeometry>,
    layers: Vec<SpriteVisual>,
    /// For each layer, the shape it is seen through.
    masks: Vec<CompositionMaskBrush>,
}

impl TileView {
    /// Gives it another shape, or the same one at another size. Its colours go on as they were.
    fn wear(&self, painter: &mut Painter, name: &str, size: (u32, u32)) -> Result<()> {
        let Some(s) = painter.picture_at(name, size)? else { return Ok(()) };
        let brush = Canvas::brush(painter, &s)?;
        self.masks.iter().try_for_each(|m| m.SetMask(&brush))
    }

    fn fit(&self, size: Vector2, radius: Option<f32>) -> Result<()> {
        self.root.SetSize(size)?;
        for layer in &self.layers {
            layer.SetSize(size)?;
        }
        let Some(clip) = &self.clip else { return Ok(()) };
        clip.SetSize(size)?;
        let short = size.X.min(size.Y);
        let r = radius.unwrap_or(short / 4.0).min(short / 2.0);
        clip.SetCornerRadius(Vector2 { X: r, Y: r })
    }
}

enum View {
    Plate(Box<PlateView>),
    Sprite(SpriteVisual),
    Tile(TileView),
}

struct Kept {
    what: What,
    version: u64,
    /// For pictures, text and signs, the size it was drawn at.
    drawn: (u32, u32),
    view: View,
}

impl Kept {
    fn visual(&self) -> Result<Visual> {
        match &self.view {
            View::Plate(p) => p.root.cast(),
            View::Sprite(s) => s.cast(),
            View::Tile(t) => t.root.cast(),
        }
    }
}

/// One window's picture.
pub struct Canvas {
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    kept: HashMap<String, Kept>,
    order: Vec<String>,
}

impl Canvas {
    pub fn new(painter: &Painter, window: isize) -> Result<Canvas> {
        let target = unsafe { painter.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(HWND(window as *mut _), true)? };
        let root = painter.compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        Ok(Canvas { _target: target, root, kept: HashMap::new(), order: Vec::new() })
    }

    /// Makes the window show these nodes, the first at the bottom. `origin` is where the window's
    /// top left corner is on the screen.
    pub fn show(&mut self, painter: &mut Painter, origin: (i32, i32), nodes: &[Node]) -> Result<()> {
        let mut changed = self.order.len() != nodes.len() || self.order.iter().zip(nodes).any(|(a, b)| *a != b.id);
        for n in nodes {
            let size = (n.rect.2 - n.rect.0, n.rect.3 - n.rect.1);
            let whole = (size.0.round().max(1.0) as u32, size.1.round().max(1.0) as u32);
            let version = match &n.what {
                What::Picture(p) => painter.versions.get(p).copied().unwrap_or(0),
                What::Tile { mask: Some(name), .. } => painter.versions.get(*name).copied().unwrap_or(0),
                What::Plate(p) => p.picture.as_ref().and_then(|name| painter.versions.get(name)).copied().unwrap_or(0),
                _ => 0,
            };
            let drawn = match n.what {
                What::Text { .. } => whole,
                What::Sign { .. } => {
                    let side = whole.0.max(whole.1).next_multiple_of(SIGN_STEP);
                    (side, side)
                }
                What::Picture(_) | What::Tile { mask: Some(_), .. } => (sharp::drawn(size.0), sharp::drawn(size.1)),
                _ => (0, 0),
            };
            let still = matches!(n.what, What::Text { .. });
            // The colours of a shape go on while it grows or changes: only the shape is made anew.
            if let (Some(k), What::Tile { mask: Some(name), .. }) = (self.kept.get_mut(&n.id), &n.what) {
                if (k.version, k.drawn) != (version, drawn) || k.what != n.what {
                    if let (true, View::Tile(t)) = (same_colours(&k.what, &n.what), &k.view) {
                        t.wear(painter, name, drawn)?;
                        (k.what, k.version, k.drawn) = (n.what.clone(), version, drawn);
                    }
                }
            }
            let current = self.kept.get(&n.id).is_some_and(|k| k.what == n.what && k.version == version && k.drawn == drawn);
            if !current {
                let view = Self::make(painter, n, drawn)?;
                self.kept.insert(n.id.clone(), Kept { what: n.what.clone(), version, drawn, view });
                changed = true;
            }
            let Some(k) = self.kept.get_mut(&n.id) else { continue };
            let visual = k.visual()?;
            // Text is only sharp on whole pixels.
            let snap = |v: f32| if still { v.round() } else { v };
            visual.SetOffset(Vector3 { X: snap(n.rect.0 - origin.0 as f32), Y: snap(n.rect.1 - origin.1 as f32), Z: 0.0 })?;
            visual.SetOpacity(n.opacity)?;
            let size = if still { Vector2 { X: whole.0 as f32, Y: whole.1 as f32 } } else { Vector2 { X: size.0.max(0.0), Y: size.1.max(0.0) } };
            match (&mut k.view, &n.what) {
                (View::Plate(p), What::Plate(plate)) => p.fit(painter, plate, size)?,
                (View::Sprite(s), _) => s.SetSize(size)?,
                (View::Tile(t), What::Tile { radius, .. }) => t.fit(size, *radius)?,
                _ => {}
            }
        }
        if changed {
            let children = self.root.Children()?;
            children.RemoveAll()?;
            for n in nodes {
                if let Some(k) = self.kept.get(&n.id) {
                    children.InsertAtTop(&k.visual()?)?;
                }
            }
            self.order = nodes.iter().map(|n| n.id.clone()).collect();
            self.kept.retain(|id, _| nodes.iter().any(|n| n.id == *id));
        }
        Ok(())
    }

    /// Lets go of what moves by itself, for a window that is put away. It is made anew, and
    /// moves again, with the next picture that has it.
    pub fn rest(&mut self) -> Result<()> {
        let moves = |k: &Kept| matches!(k.what, What::Tile { turn_ms, .. } if turn_ms > 0);
        if self.kept.values().any(moves) {
            self.kept.retain(|_, k| !moves(k));
            self.root.Children()?.RemoveAll()?;
            self.order.clear();
        }
        Ok(())
    }

    fn make(painter: &mut Painter, n: &Node, drawn: (u32, u32)) -> Result<View> {
        let none = Vector2::default();
        Ok(match &n.what {
            What::Plate(p) => View::Plate(Box::new(painter.plate(p)?)),
            What::Dot(c) => {
                let v = painter.sprite(&painter.compositor.CreateColorBrushWithColor(colour(Colour::rgb(*c)))?, none)?;
                View::Sprite(v)
            }
            What::Tile { corners, turn_ms, mask, .. } => {
                let tile = painter.tile(corners, *turn_ms, mask.is_some())?;
                if let Some(name) = mask {
                    tile.wear(painter, name, drawn)?;
                }
                View::Tile(tile)
            }
            What::Picture(name) => {
                // Not there yet: an empty place, filled when its picture comes.
                let Some(s) = painter.picture_at(name, drawn)? else { return Ok(View::Sprite(painter.compositor.CreateSpriteVisual()?)) };
                View::Sprite(Self::image(painter, &s)?)
            }
            What::Text { lines, size, ink, shade } => {
                let s = painter.words(lines, *size, *ink, *shade, drawn.0, drawn.1)?;
                View::Sprite(Self::image(painter, &s)?)
            }
            What::Sign { sign, ink, shade } => {
                let s = painter.sign(*sign, *ink, *shade, drawn.0)?;
                View::Sprite(Self::image(painter, &s)?)
            }
        })
    }

    fn image(painter: &Painter, s: &CompositionDrawingSurface) -> Result<SpriteVisual> {
        painter.sprite(&Self::brush(painter, s)?, Vector2::default())
    }

    fn brush(painter: &Painter, s: &CompositionDrawingSurface) -> Result<CompositionSurfaceBrush> {
        let brush = painter.compositor.CreateSurfaceBrushWithSurface(s)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        // Smooth when it is smaller than it was drawn, as an icon that grows is.
        brush.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::MagLinearMinLinearMipLinear)?;
        Ok(brush)
    }
}

/// Whether two tiles are the same but for the shape they are seen through. Both have one.
fn same_colours(a: &What, b: &What) -> bool {
    matches!((a, b), (What::Tile { corners: a, turn_ms: m, mask: Some(_), .. }, What::Tile { corners: b, turn_ms: n, mask: Some(_), .. }) if a == b && m == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradients_run_as_in_css() {
        let near = |a: ((f32, f32), (f32, f32)), b: ((f32, f32), (f32, f32))| [a.0 .0 - b.0 .0, a.0 .1 - b.0 .1, a.1 .0 - b.1 .0, a.1 .1 - b.1 .1].iter().all(|d| d.abs() < 0.01);
        assert!(near(ends(90, 200.0, 50.0), ((0.0, 25.0), (200.0, 25.0))));
        assert!(near(ends(0, 200.0, 50.0), ((100.0, 50.0), (100.0, 0.0))));
        assert!(near(ends(180, 200.0, 50.0), ((100.0, 0.0), (100.0, 50.0))));
        assert!(near(ends(45, 100.0, 100.0), ((0.0, 100.0), (100.0, 0.0))));
    }

    /// A dock that is turned off and on again has a new painter on a new thread. When the last
    /// thread that used COM ends, Windows unloads the compositor, and a painter made after that
    /// must not use what is left of it. In a program of its own: here other tests keep COM up.
    #[test]
    fn a_new_painter_starts_after_everything_else_let_go_of_com() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        const ALONE: &str = "ACE_RIG_PAINTERS_ALONE";
        if std::env::var_os(ALONE).is_some() {
            for _ in 0..3 {
                let one = std::thread::spawn(|| {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    }
                    drop(Painter::new().unwrap());
                });
                one.join().unwrap();
            }
            return;
        }
        let me = std::thread::current().name().unwrap().to_string();
        let ran = std::process::Command::new(std::env::current_exe().unwrap()).args([me.as_str(), "--exact", "--test-threads=1"]).env(ALONE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{}: {said}", ran.status);
    }
}
