//! What plugins draw with: `ui` (egui widgets and layout), `canvas` (free drawing with
//! mouse and keyboard input) and images (decoded off the UI thread, updatable per frame).

use crate::theme::{alpha, th};
use egui::{
    Align, Align2, Color32, ColorImage, CornerRadius, Event, EventFilter, FontId, Layout, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use mlua::{AnyUserData, Function, Lua, Table, UserData, UserDataMethods, Value};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// A colour from Lua: a theme name ("accent", "muted"...) or "#rrggbb[aa]".
pub fn color(v: &Value) -> Option<Color32> {
    let s = v.as_string()?.to_str().ok()?.to_string();
    if s.starts_with('#') {
        return crate::theme::parse_color(&s);
    }
    th().get(&s)
}

fn get<T: mlua::FromLua>(t: &Option<Table>, k: &str) -> Option<T> {
    t.as_ref().and_then(|t| t.get::<Option<T>>(k).ok().flatten())
}

fn col(t: &Option<Table>, k: &str) -> Option<Color32> {
    t.as_ref().and_then(|t| t.get::<Value>(k).ok()).and_then(|v| color(&v))
}

fn rich(text: String, o: &Option<Table>) -> RichText {
    let mut r = RichText::new(text).color(col(o, "color").unwrap_or(th().text));
    if let Some(s) = get::<f32>(o, "size") {
        r = r.size(s);
    }
    if get::<bool>(o, "mono").unwrap_or(false) {
        r = r.monospace();
    }
    if get::<bool>(o, "strong").unwrap_or(false) {
        r = r.strong();
    }
    if get::<bool>(o, "italic").unwrap_or(false) {
        r = r.italics();
    }
    r
}

// ---------------------------------------------------------------- images

pub enum ImgState {
    Loading(Arc<Mutex<Option<Result<ColorImage, String>>>>),
    Ready(TextureHandle),
    Failed(String),
}

#[derive(Clone)]
pub struct Image(pub Rc<RefCell<ImgState>>);

impl Image {
    pub fn load(path: PathBuf, ctx: &egui::Context) -> Image {
        let slot = Arc::new(Mutex::new(None));
        let (out, ctx) = (slot.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = image::open(&path)
                .map(|img| {
                    let rgba = img.to_rgba8();
                    ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba)
                })
                .map_err(|e| format!("{}: {e}", path.display()));
            *out.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
        Image(Rc::new(RefCell::new(ImgState::Loading(slot))))
    }

    pub fn from_rgba(w: usize, h: usize, rgba: &[u8], ctx: &egui::Context) -> mlua::Result<Image> {
        let img = rgba_image(w, h, rgba)?;
        Ok(Image(Rc::new(RefCell::new(ImgState::Ready(ctx.load_texture("plugin-image", img, TextureOptions::LINEAR))))))
    }

    /// The texture, once decoded.
    pub fn texture(&self, ctx: &egui::Context) -> Option<TextureHandle> {
        let mut st = self.0.borrow_mut();
        if let ImgState::Loading(slot) = &*st {
            let done = slot.lock().unwrap().take();
            match done {
                Some(Ok(img)) => *st = ImgState::Ready(ctx.load_texture("plugin-image", img, TextureOptions::LINEAR)),
                Some(Err(e)) => *st = ImgState::Failed(e),
                None => {}
            }
        }
        match &*st {
            ImgState::Ready(t) => Some(t.clone()),
            _ => None,
        }
    }
}

fn rgba_image(w: usize, h: usize, rgba: &[u8]) -> mlua::Result<ColorImage> {
    if rgba.len() != w * h * 4 {
        return Err(mlua::Error::runtime(format!("expected {}×{}×4 = {} bytes of RGBA, got {}", w, h, w * h * 4, rgba.len())));
    }
    Ok(ColorImage::from_rgba_unmultiplied([w, h], rgba))
}

impl UserData for Image {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("ready", |lua, img, ()| Ok(img.texture(&ctx(lua)).is_some()));
        m.add_method("error", |_, img, ()| {
            Ok(match &*img.0.borrow() {
                ImgState::Failed(e) => Some(e.clone()),
                _ => None,
            })
        });
        // Width and height in pixels (0, 0 while loading).
        m.add_method("size", |lua, img, ()| Ok(img.texture(&ctx(lua)).map_or((0, 0), |t| (t.resolution()[0], t.resolution()[1]))));
        // Replace the pixels: video frames, generated images.
        m.add_method("update", |lua, img, (w, h, rgba): (usize, usize, mlua::LuaString)| {
            let new = rgba_image(w, h, &rgba.as_bytes())?;
            let mut st = img.0.borrow_mut();
            match &mut *st {
                ImgState::Ready(t) => t.set(new, TextureOptions::LINEAR),
                _ => *st = ImgState::Ready(ctx(lua).load_texture("plugin-image", new, TextureOptions::LINEAR)),
            }
            Ok(())
        });
    }
}

pub fn ctx(lua: &Lua) -> egui::Context {
    lua.app_data_ref::<super::LuaApp>().map(|a| a.ctx.clone()).expect("plugin context")
}

fn image_arg(v: &AnyUserData) -> mlua::Result<Image> {
    Ok(v.borrow::<Image>()?.clone())
}

// ---------------------------------------------------------------- ui

pub struct LuaUi<'a> {
    pub ui: &'a mut Ui,
    pub md: Rc<RefCell<CommonMarkCache>>,
}

/// Run `f(ui)` with a Lua handle to `ui` that is valid only during the call.
pub fn with_ui(lua: &Lua, ui: &mut Ui, md: &Rc<RefCell<CommonMarkCache>>, f: &Function, this: Option<&Value>) -> mlua::Result<()> {
    lua.scope(|s| {
        let u = s.create_userdata(LuaUi { ui, md: md.clone() })?;
        match this {
            Some(t) => f.call::<()>((t.clone(), u)),
            None => f.call::<()>(u),
        }
    })
}

impl UserData for LuaUi<'_> {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("label", |_, u, (text, o): (String, Option<Table>)| {
            let mut l = egui::Label::new(rich(text, &o));
            if get::<bool>(&o, "wrap") == Some(false) {
                l = l.truncate();
            }
            Ok(u.ui.add(l).clicked())
        });
        m.add_method_mut("heading", |_, u, text: String| {
            u.ui.label(RichText::new(text).size(18.0).color(th().bright));
            Ok(())
        });
        m.add_method_mut("button", |_, u, (text, o): (String, Option<Table>)| {
            let primary = get::<bool>(&o, "primary").unwrap_or(false);
            let enabled = get::<bool>(&o, "enabled").unwrap_or(true);
            let mut b = if primary {
                egui::Button::new(RichText::new(text).color(th().bg)).fill(th().bright).corner_radius(CornerRadius::same(255))
            } else {
                egui::Button::new(rich(text, &o))
            };
            if get::<bool>(&o, "frame") == Some(false) {
                b = b.frame(false);
            }
            let r = u.ui.add_enabled(enabled, b);
            let r = match get::<String>(&o, "tooltip") {
                Some(t) => r.on_hover_text(t),
                None => r,
            };
            Ok(r.clicked())
        });
        m.add_method_mut("link", |_, u, text: String| Ok(u.ui.link(RichText::new(text).color(th().accent_text)).clicked()));
        m.add_method_mut("selectable", |_, u, (text, on): (String, bool)| Ok(u.ui.selectable_label(on, text).clicked()));
        m.add_method_mut("checkbox", |_, u, (text, mut on): (String, bool)| {
            u.ui.checkbox(&mut on, text);
            Ok(on)
        });
        m.add_method_mut("slider", |_, u, (mut v, min, max, o): (f64, f64, f64, Option<Table>)| {
            let mut s = egui::Slider::new(&mut v, min..=max);
            if let Some(step) = get::<f64>(&o, "step") {
                s = s.step_by(step);
            }
            if let Some(suffix) = get::<String>(&o, "suffix") {
                s = s.suffix(suffix);
            }
            u.ui.add(s);
            Ok(v)
        });
        // Returns the new text and whether Enter was pressed in it.
        m.add_method_mut("input", |_, u, (mut text, o): (String, Option<Table>)| {
            let multi = get::<bool>(&o, "multiline").unwrap_or(false);
            let mut te = if multi { egui::TextEdit::multiline(&mut text) } else { egui::TextEdit::singleline(&mut text) };
            if let Some(h) = get::<String>(&o, "hint") {
                te = te.hint_text(h);
            }
            if let Some(id) = get::<String>(&o, "id") {
                te = te.id_salt(id);
            }
            if get::<bool>(&o, "mono").unwrap_or(false) {
                te = te.code_editor();
            }
            te = te.desired_width(get::<f32>(&o, "width").unwrap_or(f32::INFINITY)).margin(vec2(8.0, 6.0));
            let r = u.ui.add(te);
            let enter = !multi && r.lost_focus() && u.ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            if get::<bool>(&o, "focus").unwrap_or(false) {
                r.request_focus();
            }
            Ok((text, enter))
        });
        m.add_method_mut("separator", |_, u, ()| {
            u.ui.add_space(6.0);
            let w = u.ui.available_width();
            let (r, _) = u.ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
            u.ui.painter().rect_filled(r, 0.0, th().line);
            u.ui.add_space(6.0);
            Ok(())
        });
        m.add_method_mut("space", |_, u, px: f32| {
            u.ui.add_space(px);
            Ok(())
        });
        m.add_method_mut("spinner", |_, u, ()| {
            u.ui.spinner();
            Ok(())
        });
        m.add_method_mut("markdown", |_, u, text: String| {
            let md = u.md.clone();
            CommonMarkViewer::new().show(u.ui, &mut md.borrow_mut(), &text);
            Ok(())
        });
        m.add_method_mut("horizontal", |lua, u, f: Function| {
            let md = u.md.clone();
            u.ui.horizontal(|ui| with_ui(lua, ui, &md, &f, None)).inner
        });
        m.add_method_mut("vertical", |lua, u, f: Function| {
            let md = u.md.clone();
            u.ui.vertical(|ui| with_ui(lua, ui, &md, &f, None)).inner
        });
        m.add_method_mut("centered", |lua, u, f: Function| {
            let md = u.md.clone();
            u.ui.vertical_centered(|ui| with_ui(lua, ui, &md, &f, None)).inner
        });
        // Lays out right to left: toolbars with buttons on the right.
        m.add_method_mut("right", |lua, u, f: Function| {
            let md = u.md.clone();
            u.ui.with_layout(Layout::right_to_left(Align::Center), |ui| with_ui(lua, ui, &md, &f, None)).inner
        });
        m.add_method_mut("scroll", |lua, u, (f, o): (Function, Option<Table>)| {
            let md = u.md.clone();
            let mut area = if get::<bool>(&o, "horizontal").unwrap_or(false) {
                egui::ScrollArea::both()
            } else {
                egui::ScrollArea::vertical()
            };
            area = area.auto_shrink(false).id_salt(get::<String>(&o, "id").unwrap_or_else(|| "plugin-scroll".into()));
            if get::<bool>(&o, "bottom").unwrap_or(false) {
                area = area.stick_to_bottom(true);
            }
            if let Some(h) = get::<f32>(&o, "height") {
                area = area.max_height(h);
            }
            area.show(u.ui, |ui| with_ui(lua, ui, &md, &f, None)).inner
        });
        // opts: border = true or a colour, to set the image off from the background.
        m.add_method_mut("image", |lua, u, (img, w, h, o): (AnyUserData, f32, f32, Option<Table>)| {
            let img = image_arg(&img)?;
            let (rect, resp) = u.ui.allocate_exact_size(vec2(w, h), Sense::click());
            if u.ui.is_rect_visible(rect) {
                match img.texture(&ctx(lua)) {
                    Some(t) => {
                        u.ui.painter().image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        u.ui.painter().rect_filled(rect, CornerRadius::same(4), th().panel);
                    }
                }
                let border = match o.as_ref().map(|t| t.get::<Value>("border")) {
                    Some(Ok(Value::Boolean(true))) => Some(th().border),
                    Some(Ok(v)) => color(&v),
                    _ => None,
                };
                if let Some(c) = border {
                    u.ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, c), egui::StrokeKind::Outside);
                }
            }
            Ok(resp.clicked())
        });
        // Width and height left in this area.
        m.add_method("available", |_, u, ()| {
            let s = u.ui.available_size();
            Ok((s.x, s.y))
        });
        m.add_method_mut("set_width", |_, u, w: f32| {
            u.ui.set_width(w);
            Ok(())
        });
        // Would an item `h` tall placed next be on screen? Lets long lists skip offscreen work.
        m.add_method("next_visible", |_, u, h: f32| {
            let r = Rect::from_min_size(u.ui.cursor().min, vec2(u.ui.available_width().max(1.0), h));
            Ok(u.ui.is_rect_visible(r))
        });
        m.add_method("pixels_per_point", |_, u, ()| Ok(u.ui.ctx().pixels_per_point()));
        m.add_method_mut("tooltip", |_, u, text: String| {
            // Tooltip on the whole area (call after drawing).
            let r = u.ui.response();
            r.on_hover_text(text);
            Ok(())
        });
        m.add_method_mut("canvas", |lua, u, (w, h, o): (f32, f32, Option<Table>)| {
            let id = u.ui.scope_id().with(("canvas", get::<String>(&o, "id").unwrap_or_default()));
            let (rect, _) = u.ui.allocate_exact_size(vec2(w, h), Sense::hover());
            let resp = u.ui.interact(rect, id, Sense::click_and_drag() | Sense::FOCUSABLE);
            if resp.clicked() || resp.drag_started() {
                resp.request_focus();
            }
            let focused = resp.has_focus();
            if focused {
                // Keep Tab, arrows and Escape for the plugin.
                let all = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
                u.ui.memory_mut(|m| m.set_focus_lock_filter(id, all));
            }
            let painter = u.ui.painter_at(rect);
            lua.create_userdata(Canvas { painter, rect, resp, focused })
        });
    }
}

// ---------------------------------------------------------------- canvas

pub struct Canvas {
    painter: Painter,
    rect: Rect,
    resp: Response,
    focused: bool,
}

impl Canvas {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + vec2(x, y)
    }
}

fn font(o: &Option<Table>) -> FontId {
    let size = get::<f32>(o, "size").unwrap_or(13.0);
    if get::<bool>(o, "mono").unwrap_or(false) { FontId::monospace(size) } else { FontId::proportional(size) }
}

fn align(s: Option<String>) -> Align2 {
    match s.as_deref() {
        Some("center") => Align2::CENTER_CENTER,
        Some("right") => Align2::RIGHT_TOP,
        Some("left-center") => Align2::LEFT_CENTER,
        Some("right-center") => Align2::RIGHT_CENTER,
        Some("center-top") => Align2::CENTER_TOP,
        _ => Align2::LEFT_TOP,
    }
}

impl UserData for Canvas {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("size", |_, c, ()| Ok((c.rect.width(), c.rect.height())));
        m.add_method("rect", |_, c, (x, y, w, h, color, radius): (f32, f32, f32, f32, Value, Option<f32>)| {
            let r = Rect::from_min_size(c.at(x, y), vec2(w, h));
            c.painter.rect_filled(r, radius.unwrap_or(0.0), self::color(&color).unwrap_or(th().text));
            Ok(())
        });
        m.add_method("stroke_rect", |_, c, (x, y, w, h, color, width, radius): (f32, f32, f32, f32, Value, Option<f32>, Option<f32>)| {
            let r = Rect::from_min_size(c.at(x, y), vec2(w, h));
            let s = Stroke::new(width.unwrap_or(1.0), self::color(&color).unwrap_or(th().text));
            c.painter.rect_stroke(r, radius.unwrap_or(0.0), s, egui::StrokeKind::Inside);
            Ok(())
        });
        m.add_method("line", |_, c, (x1, y1, x2, y2, color, width): (f32, f32, f32, f32, Value, Option<f32>)| {
            let s = Stroke::new(width.unwrap_or(1.0), self::color(&color).unwrap_or(th().text));
            c.painter.line_segment([c.at(x1, y1), c.at(x2, y2)], s);
            Ok(())
        });
        // A polyline through {x1, y1, x2, y2, ...}.
        m.add_method("path", |_, c, (pts, color, width, closed): (Vec<f32>, Value, Option<f32>, Option<bool>)| {
            let pts: Vec<Pos2> = pts.as_chunks::<2>().0.iter().map(|p| c.at(p[0], p[1])).collect();
            let s = Stroke::new(width.unwrap_or(1.0), self::color(&color).unwrap_or(th().text));
            c.painter.add(if closed.unwrap_or(false) { egui::Shape::closed_line(pts, s) } else { egui::Shape::line(pts, s) });
            Ok(())
        });
        m.add_method("circle", |_, c, (x, y, r, color): (f32, f32, f32, Value)| {
            c.painter.circle_filled(c.at(x, y), r, self::color(&color).unwrap_or(th().text));
            Ok(())
        });
        m.add_method("stroke_circle", |_, c, (x, y, r, color, width): (f32, f32, f32, Value, Option<f32>)| {
            c.painter.circle_stroke(c.at(x, y), r, Stroke::new(width.unwrap_or(1.0), self::color(&color).unwrap_or(th().text)));
            Ok(())
        });
        // Draws text; returns its width and height. opts: color, size, mono, align.
        m.add_method("text", |_, c, (x, y, s, o): (f32, f32, String, Option<Table>)| {
            let color = col(&o, "color").unwrap_or(th().text);
            let r = c.painter.text(c.at(x, y), align(get(&o, "align")), s, font(&o), color);
            Ok((r.width(), r.height()))
        });
        m.add_method("measure", |_, c, (s, o): (String, Option<Table>)| {
            let g = c.painter.layout_no_wrap(s, font(&o), Color32::WHITE);
            Ok((g.size().x, g.size().y))
        });
        m.add_method("image", |lua, c, (img, x, y, w, h): (AnyUserData, f32, f32, f32, f32)| {
            if let Some(t) = image_arg(&img)?.texture(&ctx(lua)) {
                let r = Rect::from_min_size(c.at(x, y), vec2(w, h));
                c.painter.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            Ok(())
        });
        // Pointer state relative to the canvas.
        m.add_method("pointer", |lua, c, ()| {
            let t = lua.create_table()?;
            let (pos, down, scroll, delta) = c.resp.ctx.input(|i| {
                (i.pointer.hover_pos(), i.pointer.primary_down(), i.smooth_scroll_delta, i.pointer.delta())
            });
            if let Some(p) = pos {
                t.set("x", p.x - c.rect.min.x)?;
                t.set("y", p.y - c.rect.min.y)?;
            }
            let inside = c.resp.hovered();
            t.set("inside", inside)?;
            t.set("down", down && (inside || c.resp.dragged()))?;
            t.set("clicked", c.resp.clicked())?;
            t.set("double_clicked", c.resp.double_clicked())?;
            t.set("secondary_clicked", c.resp.secondary_clicked())?;
            t.set("dragging", c.resp.dragged())?;
            t.set("dx", if c.resp.dragged() { delta.x } else { 0.0 })?;
            t.set("dy", if c.resp.dragged() { delta.y } else { 0.0 })?;
            t.set("scroll_x", if inside { scroll.x } else { 0.0 })?;
            t.set("scroll_y", if inside { scroll.y } else { 0.0 })?;
            Ok(t)
        });
        m.add_method("focused", |_, c, ()| Ok(c.focused));
        m.add_method("focus", |_, c, ()| {
            c.resp.request_focus();
            Ok(())
        });
        // Keyboard input while focused, removed so nothing else sees it:
        // { text = "a" } for typed text, { key = "Enter", ctrl, shift, alt } for keys.
        m.add_method("keys", |lua, c, ()| {
            let out = lua.create_table()?;
            if !c.focused {
                return Ok(out);
            }
            let mut taken = Vec::new();
            c.resp.ctx.input_mut(|i| {
                i.events.retain(|e| {
                    match e {
                        Event::Text(s) | Event::Paste(s) => {
                            taken.push((Some(s.clone()), None, egui::Modifiers::NONE));
                            false
                        }
                        Event::Key { key, pressed: true, .. } if crate::keys::is_modifier(*key) => false,
                        Event::Key { key, pressed: true, modifiers, .. } => {
                            taken.push((None, Some(*key), *modifiers));
                            false
                        }
                        Event::Copy => {
                            taken.push((None, Some(egui::Key::C), egui::Modifiers::CTRL));
                            false
                        }
                        Event::Cut => {
                            taken.push((None, Some(egui::Key::X), egui::Modifiers::CTRL));
                            false
                        }
                        _ => true,
                    }
                })
            });
            for (n, (text, key, m)) in taken.into_iter().enumerate() {
                let e = lua.create_table()?;
                if let Some(t) = text {
                    e.set("text", t)?;
                }
                if let Some(k) = key {
                    e.set("key", k.name())?;
                }
                e.set("ctrl", m.ctrl || m.command)?;
                e.set("shift", m.shift)?;
                e.set("alt", m.alt)?;
                out.set(n + 1, e)?;
            }
            Ok(out)
        });
    }
}

/// Accent tint for plugin hover states, exposed in `zenne.theme()`.
pub fn theme_table(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let p = th();
    for (k, _) in crate::theme::FIELDS {
        let [r, g, b, a] = p.get(k).unwrap_or_default().to_srgba_unmultiplied();
        t.set(*k, if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") })?;
    }
    t.set("dark", p.dark)?;
    let [r, g, b, a] = alpha(p.accent, 60).to_srgba_unmultiplied();
    t.set("accent_soft", format!("#{r:02x}{g:02x}{b:02x}{a:02x}"))?;
    Ok(t)
}
