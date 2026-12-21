//! Lua plugins. Each plugin is a folder in `~/.config/zenne/plugins/` with a `plugin.lua`.
//! A plugin runs in its own Lua state, only when enabled in Settings → Plugins, and gets
//! a `zenne` table to register commands, file openers, sidebar panels and event handlers.
//! The API is documented in `docs/plugins.md`.

mod api;
mod proc;
pub mod ui;

use egui_commonmark::CommonMarkCache;
use mlua::{Function, Lua, Table, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A plugin call that runs longer than this is stopped, so a bad loop can't freeze Zenne.
const TIME_LIMIT: Duration = Duration::from_secs(3);

/// Plugins shipped with Zenne, installed into the plugins folder on first run.
const BUNDLED: &[(&str, &str)] = &[("pdf-viewer", include_str!("../../plugins/pdf-viewer/plugin.lua"))];

/// What plugins can see of the app, refreshed before plugin code runs.
#[derive(Default)]
pub struct Host {
    pub vault: Option<PathBuf>,
    pub note: Option<PathBuf>,
    pub text: String,
    /// Changes plugins asked for, applied by the app after the call.
    pub requests: Vec<Request>,
}

pub enum Request {
    SetText(String),
    Insert(String),
    Open(PathBuf),
    Notify(String),
}

/// Per-Lua-state data reachable from API functions.
pub struct LuaApp {
    pub ctx: egui::Context,
    deadline: Cell<Option<Instant>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Right,
}

struct CommandDef {
    id: String,
    title: String,
    key: Option<String>,
    run: Function,
}

struct OpenerDef {
    exts: Vec<String>,
    open: Function,
}

struct PanelDef {
    id: String,
    title: String,
    icon: String,
    side: Side,
    draw: Function,
}

#[derive(Default)]
struct Reg {
    commands: Vec<CommandDef>,
    openers: Vec<OpenerDef>,
    panels: Vec<PanelDef>,
    events: Vec<(String, Function)>,
    status: Option<String>,
}

struct Runtime {
    lua: Lua,
    reg: Rc<RefCell<Reg>>,
    md: Rc<RefCell<CommonMarkCache>>,
}

pub struct Plugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub dir: PathBuf,
    pub enabled: bool,
    pub error: Option<String>,
    /// Bumped on every (re)load, so open views of an old load are recognised as stale.
    generation: u64,
    rt: Option<Runtime>,
}

/// A file shown in the centre by a plugin's opener.
pub struct FileView {
    pub plugin: String,
    pub path: PathBuf,
    generation: u64,
    view: Table,
}

pub struct PanelInfo {
    pub key: String,
    pub title: String,
    pub icon: String,
}

pub struct Plugins {
    pub list: Vec<Plugin>,
    pub host: Rc<RefCell<Host>>,
    ctx: egui::Context,
    next_gen: u64,
}

pub fn dir() -> Option<PathBuf> {
    crate::settings::config_dir().map(|d| d.join("plugins"))
}

/// `-- key: value` lines at the top of plugin.lua.
fn header(src: &str) -> impl Iterator<Item = (String, String)> + '_ {
    src.lines()
        .map_while(|l| l.trim_start().strip_prefix("--"))
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
}

/// First line of a Lua error, without the traceback.
fn short(e: &mlua::Error) -> String {
    let s = e.to_string();
    let s = s.split("\nstack traceback").next().unwrap_or(&s);
    s.trim_start_matches("runtime error: ").trim().to_string()
}

impl Plugins {
    pub fn new(ctx: egui::Context) -> Self {
        let mut p = Plugins { list: Vec::new(), host: Default::default(), ctx, next_gen: 1 };
        install_bundled();
        p.discover();
        p
    }

    fn enabled_file() -> Option<PathBuf> {
        dir().map(|d| d.join(".enabled"))
    }

    fn enabled_set() -> BTreeSet<String> {
        Self::enabled_file()
            .and_then(|f| fs::read_to_string(f).ok())
            .map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
            .unwrap_or_default()
    }

    fn save_enabled(&self) {
        let Some(f) = Self::enabled_file() else { return };
        let ids: Vec<&str> = self.list.iter().filter(|p| p.enabled).map(|p| p.id.as_str()).collect();
        let _ = fs::write(f, ids.join("\n") + "\n");
    }

    /// Find plugin folders and load the enabled ones. Keeps loaded plugins as they are.
    pub fn discover(&mut self) {
        let enabled = Self::enabled_set();
        let mut dirs: Vec<PathBuf> = dir()
            .and_then(|d| fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("plugin.lua").is_file())
            .collect();
        dirs.sort();
        self.list.retain(|p| dirs.contains(&p.dir));
        for d in dirs {
            if self.list.iter().any(|p| p.dir == d) {
                continue;
            }
            let id = crate::vault::note_name(&d);
            let src = fs::read_to_string(d.join("plugin.lua")).unwrap_or_default();
            let mut p = Plugin {
                name: id.clone(),
                id,
                version: String::new(),
                description: String::new(),
                dir: d,
                enabled: false,
                error: None,
                generation: 0,
                rt: None,
            };
            for (k, v) in header(&src) {
                match k.as_str() {
                    "name" => p.name = v,
                    "version" => p.version = v,
                    "description" => p.description = v,
                    _ => {}
                }
            }
            p.enabled = enabled.contains(&p.id);
            self.list.push(p);
        }
        for i in 0..self.list.len() {
            if self.list[i].enabled && self.list[i].rt.is_none() && self.list[i].error.is_none() {
                self.load(i);
            }
        }
    }

    pub fn set_enabled(&mut self, i: usize, on: bool) {
        self.list[i].enabled = on;
        self.list[i].error = None;
        if on {
            self.load(i);
        } else {
            self.list[i].rt = None;
        }
        self.save_enabled();
    }

    pub fn reload(&mut self, i: usize) {
        self.list[i].rt = None;
        self.list[i].error = None;
        if self.list[i].enabled {
            self.load(i);
        }
    }

    fn load(&mut self, i: usize) {
        let generation = self.next_gen;
        self.next_gen += 1;
        let p = &mut self.list[i];
        p.generation = generation;
        match start(&p.id, &p.dir, self.host.clone(), &self.ctx) {
            Ok(rt) => {
                p.rt = Some(rt);
                p.error = None;
            }
            Err(e) => {
                p.rt = None;
                p.error = Some(short(&e));
            }
        }
    }

    // ---------------------------------------------------------------- what plugins registered

    /// (command id, title, default key) of every loaded plugin command.
    pub fn commands(&self) -> Vec<(String, String, Option<String>)> {
        let mut out = Vec::new();
        for p in &self.list {
            let Some(rt) = &p.rt else { continue };
            for c in &rt.reg.borrow().commands {
                out.push((format!("plugin.{}.{}", p.id, c.id), format!("{}: {}", p.name, c.title), c.key.clone()));
            }
        }
        out
    }

    /// File extensions plugins can open (lowercase, no dot).
    pub fn extensions(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .list
            .iter()
            .filter_map(|p| p.rt.as_ref())
            .flat_map(|rt| rt.reg.borrow().openers.iter().flat_map(|o| o.exts.clone()).collect::<Vec<_>>())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn panels(&self, side: Side) -> Vec<PanelInfo> {
        let mut out = Vec::new();
        for p in &self.list {
            let Some(rt) = &p.rt else { continue };
            for d in rt.reg.borrow().panels.iter().filter(|d| d.side == side) {
                out.push(PanelInfo { key: format!("{}/{}", p.id, d.id), title: d.title.clone(), icon: d.icon.clone() });
            }
        }
        out
    }

    pub fn statuses(&self) -> Vec<String> {
        self.list.iter().filter_map(|p| p.rt.as_ref()?.reg.borrow().status.clone()).collect()
    }

    // ---------------------------------------------------------------- calling into plugins

    /// Run `f` with the time limit armed; on error remember it on the plugin.
    fn guarded<R>(p: &mut Plugin, f: impl FnOnce(&Runtime) -> mlua::Result<R>) -> Result<R, String> {
        let Some(rt) = &p.rt else { return Err("not loaded".into()) };
        arm(&rt.lua);
        let r = f(rt);
        disarm(&rt.lua);
        r.map_err(|e| {
            let m = short(&e);
            p.error = Some(m.clone());
            m
        })
    }

    pub fn run_command(&mut self, id: &str) -> Option<String> {
        let rest = id.strip_prefix("plugin.")?;
        let (pid, cid) = rest.split_once('.')?;
        let p = self.list.iter_mut().find(|p| p.id == pid)?;
        let run = p.rt.as_ref()?.reg.borrow().commands.iter().find(|c| c.id == cid)?.run.clone();
        Self::guarded(p, |_| run.call::<()>(())).err()
    }

    /// Open `path` with the plugin that handles its extension.
    pub fn open(&mut self, path: &Path) -> Option<Result<FileView, String>> {
        let ext = path.extension()?.to_string_lossy().to_lowercase();
        let p = self
            .list
            .iter_mut()
            .find(|p| p.rt.as_ref().is_some_and(|rt| rt.reg.borrow().openers.iter().any(|o| o.exts.contains(&ext))))?;
        let open = p.rt.as_ref()?.reg.borrow().openers.iter().find(|o| o.exts.contains(&ext))?.open.clone();
        let path_s = path.to_string_lossy().into_owned();
        let (id, generation) = (p.id.clone(), p.generation);
        Some(Self::guarded(p, |_| open.call::<Table>(path_s)).map(|view| FileView { plugin: id, path: path.to_path_buf(), generation, view }))
    }

    pub fn view_title(&self, v: &FileView) -> Option<String> {
        v.view.get::<Option<String>>("title").ok().flatten()
    }

    pub fn draw_view(&mut self, v: &FileView, ui: &mut egui::Ui) {
        let Some(p) = self.list.iter_mut().find(|p| p.id == v.plugin && p.generation == v.generation && p.rt.is_some()) else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("The plugin that showed this file was reloaded or turned off. Open the file again.").color(crate::theme::th().muted));
            });
            return;
        };
        let draw = match v.view.get::<Function>("draw") {
            Ok(f) => f,
            Err(_) => {
                error_label(ui, "This view has no draw function.");
                return;
            }
        };
        let this = Value::Table(v.view.clone());
        if let Err(e) = Self::guarded(p, |rt| ui::with_ui(&rt.lua, ui, &rt.md, &draw, Some(&this))) {
            error_label(ui, &e);
        }
    }

    pub fn close_view(&mut self, v: FileView) {
        let Some(p) = self.list.iter_mut().find(|p| p.id == v.plugin && p.generation == v.generation) else { return };
        if let Ok(Some(close)) = v.view.get::<Option<Function>>("close") {
            let this = v.view.clone();
            let _ = Self::guarded(p, |_| close.call::<()>(this));
        }
    }

    pub fn draw_panel(&mut self, key: &str, ui: &mut egui::Ui) {
        let Some((pid, did)) = key.split_once('/') else { return };
        let Some(p) = self.list.iter_mut().find(|p| p.id == pid) else { return };
        let Some(draw) = p.rt.as_ref().and_then(|rt| rt.reg.borrow().panels.iter().find(|d| d.id == did).map(|d| d.draw.clone()))
        else {
            ui.label(egui::RichText::new("This panel's plugin is turned off.").color(crate::theme::th().muted));
            return;
        };
        if let Err(e) = Self::guarded(p, |rt| ui::with_ui(&rt.lua, ui, &rt.md, &draw, None)) {
            error_label(ui, &e);
        }
    }

    /// Call every handler registered with `zenne.on(event, fn)`.
    pub fn emit(&mut self, event: &str, arg: &str) {
        for p in &mut self.list {
            let Some(rt) = &p.rt else { continue };
            let handlers: Vec<Function> = rt.reg.borrow().events.iter().filter(|(e, _)| e == event).map(|(_, f)| f.clone()).collect();
            for h in handlers {
                let _ = Self::guarded(p, |_| h.call::<()>(arg.to_string()));
            }
        }
    }
}

fn error_label(ui: &mut egui::Ui, e: &str) {
    ui.add(egui::Label::new(egui::RichText::new(format!("Plugin error: {e}")).color(crate::theme::th().red).size(12.5)).wrap());
}

fn arm(lua: &Lua) {
    if let Some(a) = lua.app_data_ref::<LuaApp>() {
        a.deadline.set(Some(Instant::now() + TIME_LIMIT));
    }
}

fn disarm(lua: &Lua) {
    if let Some(a) = lua.app_data_ref::<LuaApp>() {
        a.deadline.set(None);
    }
}

fn start(id: &str, dir: &Path, host: Rc<RefCell<Host>>, ctx: &egui::Context) -> mlua::Result<Runtime> {
    let lua = Lua::new();
    lua.set_app_data(LuaApp { ctx: ctx.clone(), deadline: Cell::new(None) });
    lua.set_hook(mlua::HookTriggers::new().every_nth_instruction(100_000), |lua, _| {
        let late = lua.app_data_ref::<LuaApp>().and_then(|a| a.deadline.get()).is_some_and(|d| Instant::now() > d);
        if late {
            Err(mlua::Error::runtime(format!("stopped: took longer than {} s", TIME_LIMIT.as_secs())))
        } else {
            Ok(mlua::VmState::Continue)
        }
    })?;
    let reg = Rc::new(RefCell::new(Reg::default()));
    api::install(&lua, id, dir, reg.clone(), host)?;
    let src = fs::read_to_string(dir.join("plugin.lua")).map_err(mlua::Error::external)?;
    arm(&lua);
    let r = lua.load(src).set_name(format!("@{id}/plugin.lua")).exec();
    disarm(&lua);
    r?;
    Ok(Runtime { lua, reg, md: Default::default() })
}

fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Copy bundled plugins into the plugins folder (and enable them) on first run. Later
/// versions replace the copy only while it's unchanged, so local edits are kept. A bundled
/// plugin the user deleted stays deleted.
fn install_bundled() {
    let Some(d) = dir() else { return };
    let marker = d.join(".bundled");
    // "id hash-of-installed-text" per line.
    let mut done: Vec<(String, String)> = fs::read_to_string(&marker)
        .unwrap_or_default()
        .lines()
        .map(|l| {
            let (id, h) = l.split_once(' ').unwrap_or((l, ""));
            (id.to_string(), h.to_string())
        })
        .collect();
    let mut enabled = Plugins::enabled_set();
    let mut changed = false;
    for (id, src) in BUNDLED {
        let file = d.join(id).join("plugin.lua");
        let new = fnv(src);
        match done.iter_mut().find(|(d, _)| d == id) {
            None => {
                if !file.exists() && fs::create_dir_all(d.join(id)).is_ok() && fs::write(&file, src).is_ok() {
                    enabled.insert(id.to_string());
                }
                done.push((id.to_string(), new));
                changed = true;
            }
            Some((_, old)) if *old != new => {
                let current = fs::read_to_string(&file).ok();
                if current.as_deref().map(fnv).as_deref() == Some(old.as_str()) && fs::write(&file, src).is_ok() {
                    *old = new;
                    changed = true;
                }
            }
            Some(_) => {}
        }
    }
    if changed {
        let _ = fs::create_dir_all(&d);
        let text: String = done.iter().map(|(id, h)| format!("{id} {h}\n")).collect();
        let _ = fs::write(&marker, text);
        if let Some(f) = Plugins::enabled_file() {
            let _ = fs::write(f, enabled.into_iter().collect::<Vec<_>>().join("\n") + "\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(src: &str) -> (Plugins, tempdir::Dir) {
        let d = tempdir::Dir::new();
        fs::create_dir_all(d.0.join("p")).unwrap();
        fs::write(d.0.join("p/plugin.lua"), src).unwrap();
        let ctx = egui::Context::default();
        let host: Rc<RefCell<Host>> = Default::default();
        let mut p = Plugin {
            id: "p".into(),
            name: "P".into(),
            version: String::new(),
            description: String::new(),
            dir: d.0.join("p"),
            enabled: true,
            error: None,
            generation: 1,
            rt: None,
        };
        match start("p", &p.dir, host.clone(), &ctx) {
            Ok(rt) => p.rt = Some(rt),
            Err(e) => p.error = Some(short(&e)),
        }
        (Plugins { list: vec![p], host, ctx, next_gen: 2 }, d)
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Dir {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let p = std::env::temp_dir().join(format!("zenne-plugin-test-{}-{n}", std::process::id()));
                let _ = std::fs::remove_dir_all(&p);
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    /// Run one headless egui frame.
    fn frame(ctx: &egui::Context, mut f: impl FnMut(&mut egui::Ui)) {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| f(ui));
        });
        out.textures_delta.clear();
    }

    #[test]
    fn registers_and_runs() {
        let (mut ps, _d) = plugin(
            r##"
            zenne.command { id = "hello", title = "Say hello", key = "Ctrl+Shift+H", run = function()
                zenne.set_text((zenne.text() or "") .. "!")
                zenne.notify("hi")
            end }
            zenne.opener { extensions = { ".TXTX" }, open = function(path) return { title = "T", draw = function(self, ui) end } end }
            zenne.panel { id = "side", title = "Side", side = "right", draw = function(ui) ui:label("x") end }
            seen = {}
            zenne.on("save", function(p) table.insert(seen, p) end)
            zenne.command { id = "seen", run = function() zenne.status(#seen .. " saves") end }
            "##,
        );
        assert!(ps.list[0].error.is_none(), "{:?}", ps.list[0].error);
        let cmds = ps.commands();
        assert_eq!(cmds[0].0, "plugin.p.hello");
        assert_eq!(cmds[0].2.as_deref(), Some("Ctrl+Shift+H"));
        assert_eq!(ps.extensions(), vec!["txtx".to_string()]);
        assert_eq!(ps.panels(Side::Right)[0].key, "p/side");

        {
            let mut h = ps.host.borrow_mut();
            h.note = Some("/v/a.md".into());
            h.text = "abc".into();
        }
        assert!(ps.run_command("plugin.p.hello").is_none());
        let reqs = std::mem::take(&mut ps.host.borrow_mut().requests);
        assert!(matches!(&reqs[0], Request::SetText(t) if t == "abc!"));
        assert!(matches!(&reqs[1], Request::Notify(t) if t == "hi"));

        ps.emit("save", "/v/a.md");
        ps.emit("save", "/v/b.md");
        ps.run_command("plugin.p.seen");
        assert_eq!(ps.statuses(), vec!["2 saves".to_string()]);

        let v = ps.open(Path::new("/x/file.txtx")).unwrap().unwrap();
        assert_eq!(ps.view_title(&v).as_deref(), Some("T"));
        assert!(ps.open(Path::new("/x/file.other")).is_none());
    }

    #[test]
    fn errors_are_caught_and_reported() {
        let (ps, _d) = plugin("zenne.command { title = 'no id' }");
        assert!(ps.list[0].error.as_deref().unwrap().contains("missing or wrong field `id`"));
        let (ps, _d) = plugin("this is not lua");
        assert!(ps.list[0].error.is_some());
    }

    #[test]
    fn runaway_loops_are_stopped() {
        let (mut ps, _d) = plugin("zenne.command { id = 'spin', run = function() while true do end end }");
        let t = Instant::now();
        let e = ps.run_command("plugin.p.spin").unwrap();
        assert!(e.contains("took longer"), "{e}");
        assert!(t.elapsed() < TIME_LIMIT + Duration::from_secs(2));
        // Still usable afterwards.
        assert!(ps.list[0].rt.is_some());
    }

    #[test]
    fn draws_widgets_canvas_and_images() {
        let (mut ps, _d) = plugin(
            r##"
            local img = zenne.image(2, 1, "\255\0\0\255\0\255\0\255")
            zenne.opener { extensions = { "demo" }, open = function(path)
                return { n = 0, text = "hi", draw = function(self, ui)
                    self.n = self.n + 1
                    ui:heading("Demo")
                    ui:horizontal(function(ui)
                        ui:label("a", { color = "accent", size = 11, mono = true })
                        if ui:button("b", { primary = true }) then end
                        self.text = ui:input(self.text, { hint = "type" })
                    end)
                    ui:scroll(function(ui)
                        assert(ui:next_visible(10))
                        ui:image(img, 20, 10)
                        local c = ui:canvas(100, 50, { id = "c" })
                        local w, h = c:size()
                        assert(w == 100 and h == 50)
                        c:rect(0, 0, 10, 10, "#ff000080", 2)
                        c:line(0, 0, 10, 10, "muted", 2)
                        c:path({ 0, 0, 5, 5, 10, 0 }, "text", 1, true)
                        local tw = c:text(0, 0, "x", { size = 12, mono = true })
                        assert(tw > 0)
                        c:image(img, 0, 0, 4, 2)
                        local p = c:pointer()
                        assert(p.inside == false)
                        assert(#c:keys() == 0)
                    end, { id = "s" })
                    ui:markdown("**bold** text")
                    ui:separator()
                    assert(img:ready())
                    local iw, ih = img:size()
                    assert((iw == 2 and ih == 1) or (self.n > 1 and iw == 1))
                    img:update(1, 1, "\0\0\0\255")
                end }
            end }
            "##,
        );
        assert!(ps.list[0].error.is_none(), "{:?}", ps.list[0].error);
        let v = ps.open(Path::new("/x/a.demo")).unwrap().unwrap();
        let ctx = ps.ctx.clone();
        for _ in 0..2 {
            frame(&ctx, |ui| ps.draw_view(&v, ui));
        }
        assert!(ps.list[0].error.is_none(), "{:?}", ps.list[0].error);
        assert_eq!(v.view.get::<i64>("n").unwrap(), 2);
    }

    #[test]
    fn processes_and_pty() {
        let (mut ps, _d) = plugin(
            r##"
            zenne.command { id = "run", run = function()
                local out, code = zenne.exec("sh", { "-c", "printf hello; exit 3" })
                assert(out == "hello" and code == 3, tostring(out) .. tostring(code))
                local none, nc, err = zenne.exec("no-such-program-zenne")
                assert(none == nil and nc == nil and err ~= "")
                P = zenne.spawn { cmd = "sh", args = { "-c", "read x; echo got $x" } }
                P:write("abc\n")
                T = zenne.spawn { cmd = "sh", args = { "-c", "tty; stty size" }, pty = true, cols = 100, rows = 30 }
            end }
            zenne.command { id = "check", run = function()
                local o = P:read()
                assert(o == "got abc\n", o)
                assert(P:exit_code() == 0)
                local t = T:read()
                assert(t:find("/dev/pts/") and t:find("30 100"), t)
            end }
            "##,
        );
        assert!(ps.run_command("plugin.p.run").is_none(), "{:?}", ps.list[0].error);
        std::thread::sleep(Duration::from_millis(500));
        assert!(ps.run_command("plugin.p.check").is_none(), "{:?}", ps.list[0].error);
    }

    /// The complete example in docs/plugins.md runs as documented.
    #[test]
    fn docs_example_works() {
        let doc = include_str!("../../docs/plugins.md");
        let start = doc.rfind("```lua").unwrap() + 6;
        let src = &doc[start..start + doc[start..].find("```").unwrap()];
        let (mut ps, _d) = plugin(src);
        assert!(ps.list[0].error.is_none(), "{:?}", ps.list[0].error);
        {
            let mut h = ps.host.borrow_mut();
            h.note = Some("/v/a.md".into());
            h.text = "one two three".into();
        }
        ps.emit("open", "/v/a.md");
        assert_eq!(ps.statuses(), vec!["3 / 500 words".to_string()]);
        ps.run_command("plugin.p.goal-up");
        assert_eq!(ps.statuses(), vec!["3 / 600 words".to_string()]);
    }

    #[test]
    fn header_is_read() {
        let h: Vec<_> = header("-- name: PDF viewer\n-- version: 1.0\n-- just a comment\nlocal x = 1\n-- description: no").collect();
        assert_eq!(h, vec![("name".into(), "PDF viewer".into()), ("version".into(), "1.0".into())]);
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    /// Click the text `label` in the plugin's file view: returns the view after.
    fn click(src: &str, file: &str, label: &str) -> (Plugins, FileView) {
        let d = std::env::temp_dir().join(format!("zenne-click-{}-{}", std::process::id(), file.len()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("plugin.lua"), src).unwrap();
        let ctx = egui::Context::default();
        let rt = start("p", &d, Default::default(), &ctx).unwrap();
        let p = Plugin { id: "p".into(), name: "p".into(), version: "".into(), description: "".into(), dir: d.clone(), enabled: true, error: None, generation: 1, rt: Some(rt) };
        let mut ps = Plugins { list: vec![p], host: Default::default(), ctx: ctx.clone(), next_gen: 2 };
        let v = ps.open(Path::new(file)).unwrap().unwrap();
        let rect = Cell::new(None);
        let run = |events: Vec<egui::Event>, ps: &mut Plugins| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| ps.draw_view(&v, ui));
            });
            out.textures_delta.clear();
            for s in &out.shapes {
                if let egui::epaint::Shape::Text(t) = &s.shape
                    && t.galley.text() == label
                {
                    rect.set(Some(t.visual_bounding_rect()));
                }
            }
        };
        run(vec![], &mut ps);
        run(vec![], &mut ps);
        let c = rect.get().unwrap_or_else(|| panic!("no {label}")).center();
        run(vec![egui::Event::PointerMoved(c)], &mut ps);
        run(vec![egui::Event::PointerButton { pos: c, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }], &mut ps);
        run(vec![egui::Event::PointerButton { pos: c, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }], &mut ps);
        run(vec![], &mut ps);
        assert!(ps.list[0].error.is_none(), "{:?}", ps.list[0].error);
        let _ = fs::remove_dir_all(&d);
        (ps, v)
    }

    #[test]
    fn buttons_click() {
        let (_ps, v) = click(
            r#"
            zenne.opener { extensions = { "demo" }, open = function(path)
                return { clicks = 0, draw = function(self, ui)
                    ui:horizontal(function(ui)
                        ui:label("Page")
                        ui:right(function(ui)
                            if ui:button("+") then self.clicks = self.clicks + 1 end
                        end)
                    end)
                end }
            end }
        "#,
            "/a.demo",
            "+",
        );
        assert_eq!(v.view.get::<i64>("clicks").unwrap(), 1);
    }

    #[test]
    fn pdf_zoom_button() {
        let pdf = "/usr/share/doc/shared-mime-info/shared-mime-info-spec.pdf";
        if !Path::new(pdf).exists() {
            return;
        }
        let (_ps, v) = click(BUNDLED[0].1, pdf, "+");
        assert!(v.view.get::<f64>("zoom").unwrap() > 1.1);
    }
}
