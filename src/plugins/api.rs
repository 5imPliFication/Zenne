//! The `zenne` table every plugin sees. Reference: `docs/plugins.md`.

use super::proc::{Proc, Spec, exec};
use super::ui::{Image, ctx, theme_table};
use super::{CommandDef, Host, OpenerDef, PanelDef, Reg, Request, Side};
use mlua::{Function, Lua, Table, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn req<T: mlua::FromLua>(t: &Table, k: &str) -> mlua::Result<T> {
    t.get::<T>(k).map_err(|_| mlua::Error::runtime(format!("missing or wrong field `{k}`")))
}

fn strings(v: Option<Table>) -> mlua::Result<Vec<String>> {
    v.map(|t| t.sequence_values::<String>().collect()).unwrap_or(Ok(Vec::new()))
}

/// Resolve a path given by a plugin: absolute, or relative to the vault.
fn vault_path(host: &Rc<RefCell<Host>>, p: &str) -> PathBuf {
    let p = Path::new(p);
    match &host.borrow().vault {
        Some(v) if p.is_relative() => v.join(p),
        _ => p.to_path_buf(),
    }
}

pub fn install(lua: &Lua, id: &str, dir: &Path, reg: Rc<RefCell<Reg>>, host: Rc<RefCell<Host>>) -> mlua::Result<()> {
    let z = lua.create_table()?;
    z.set("plugin_id", id)?;
    z.set("plugin_dir", dir.to_string_lossy().as_ref())?;
    z.set("api_version", 1)?;

    // ------------------------------------------------ registration
    let r = reg.clone();
    z.set(
        "command",
        lua.create_function(move |_, t: Table| {
            r.borrow_mut().commands.push(CommandDef {
                id: req(&t, "id")?,
                title: t.get::<Option<String>>("title")?.unwrap_or_else(|| t.get::<String>("id").unwrap_or_default()),
                key: t.get("key")?,
                run: req(&t, "run")?,
            });
            Ok(())
        })?,
    )?;
    let r = reg.clone();
    z.set(
        "opener",
        lua.create_function(move |_, t: Table| {
            let exts = strings(t.get("extensions")?)?.into_iter().map(|e| e.trim_start_matches('.').to_lowercase()).collect();
            r.borrow_mut().openers.push(OpenerDef { exts, open: req(&t, "open")? });
            Ok(())
        })?,
    )?;
    let r = reg.clone();
    z.set(
        "panel",
        lua.create_function(move |_, t: Table| {
            let side = match t.get::<Option<String>>("side")?.as_deref() {
                Some("right") => Side::Right,
                _ => Side::Left,
            };
            let title: String = req(&t, "title")?;
            let icon = t.get::<Option<String>>("icon")?.unwrap_or_else(|| title.chars().take(1).collect());
            r.borrow_mut().panels.push(PanelDef { id: req(&t, "id")?, title, icon, side, draw: req(&t, "draw")? });
            Ok(())
        })?,
    )?;
    let r = reg.clone();
    z.set(
        "on",
        lua.create_function(move |_, (event, f): (String, Function)| {
            r.borrow_mut().events.push((event, f));
            Ok(())
        })?,
    )?;
    let r = reg.clone();
    z.set(
        "status",
        lua.create_function(move |lua, text: Option<String>| {
            r.borrow_mut().status = text;
            ctx(lua).request_repaint();
            Ok(())
        })?,
    )?;

    // ------------------------------------------------ the app
    let h = host.clone();
    z.set(
        "notify",
        lua.create_function(move |_, text: String| {
            h.borrow_mut().requests.push(Request::Notify(text));
            Ok(())
        })?,
    )?;
    let h = host.clone();
    z.set("vault", lua.create_function(move |_, ()| Ok(h.borrow().vault.as_ref().map(|p| p.to_string_lossy().into_owned())))?)?;
    let h = host.clone();
    z.set("note", lua.create_function(move |_, ()| Ok(h.borrow().note.as_ref().map(|p| p.to_string_lossy().into_owned())))?)?;
    let h = host.clone();
    z.set(
        "text",
        lua.create_function(move |_, ()| {
            let h = h.borrow();
            Ok(h.note.is_some().then(|| h.text.clone()))
        })?,
    )?;
    let h = host.clone();
    z.set(
        "set_text",
        lua.create_function(move |_, s: String| {
            let mut h = h.borrow_mut();
            h.text = s.clone();
            h.requests.push(Request::SetText(s));
            Ok(())
        })?,
    )?;
    let h = host.clone();
    z.set(
        "insert",
        lua.create_function(move |_, s: String| {
            h.borrow_mut().requests.push(Request::Insert(s));
            Ok(())
        })?,
    )?;
    let h = host.clone();
    z.set(
        "open",
        lua.create_function(move |_, p: String| {
            let path = vault_path(&h, &p);
            h.borrow_mut().requests.push(Request::Open(path));
            Ok(())
        })?,
    )?;
    let h = host.clone();
    z.set(
        "files",
        lua.create_function(move |_, ext: Option<String>| {
            let Some(root) = h.borrow().vault.clone() else { return Ok(Vec::new()) };
            let ext = ext.map(|e| e.trim_start_matches('.').to_lowercase());
            let mut out = Vec::new();
            walk(&root, &mut |p| {
                if ext.as_ref().is_none_or(|e| p.extension().is_some_and(|x| x.to_string_lossy().to_lowercase() == *e)) {
                    out.push(p.to_string_lossy().into_owned());
                }
            });
            out.sort();
            Ok(out)
        })?,
    )?;
    z.set("theme", lua.create_function(|lua, ()| theme_table(lua))?)?;
    z.set(
        "repaint",
        lua.create_function(|lua, ms: Option<u64>| {
            match ms {
                Some(ms) => ctx(lua).request_repaint_after(Duration::from_millis(ms)),
                None => ctx(lua).request_repaint(),
            }
            Ok(())
        })?,
    )?;

    // ------------------------------------------------ files, processes, images
    let cache = cache_dir(id);
    z.set(
        "cache_dir",
        lua.create_function(move |_, ()| {
            let _ = std::fs::create_dir_all(&cache);
            Ok(cache.to_string_lossy().into_owned())
        })?,
    )?;
    let h = host.clone();
    z.set(
        "stat",
        lua.create_function(move |lua, p: String| {
            let Ok(m) = std::fs::metadata(vault_path(&h, &p)) else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("size", m.len())?;
            t.set("dir", m.is_dir())?;
            let mtime = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
            t.set("mtime", mtime)?;
            Ok(Some(t))
        })?,
    )?;
    z.set(
        "now",
        lua.create_function(|_, ()| Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())))?,
    )?;
    z.set(
        "hash",
        lua.create_function(|_, s: mlua::LuaString| {
            // FNV-1a: stable across runs, good enough for cache keys.
            let mut h: u64 = 0xcbf29ce484222325;
            for b in s.as_bytes().iter() {
                h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
            }
            Ok(format!("{h:016x}"))
        })?,
    )?;
    z.set(
        "exec",
        lua.create_function(|lua, (cmd, args, cwd): (String, Option<Table>, Option<String>)| {
            match exec(&cmd, &strings(args)?, cwd.as_deref()) {
                Ok((out, code, err)) => Ok((Value::String(lua.create_string(out)?), Some(code), Value::String(lua.create_string(err)?))),
                Err(e) => Ok((Value::Nil, None, Value::String(lua.create_string(e.to_string())?))),
            }
        })?,
    )?;
    z.set(
        "spawn",
        lua.create_function(|lua, t: Table| {
            let env: Vec<(String, String)> = match t.get::<Option<Table>>("env")? {
                Some(e) => e.pairs::<String, String>().collect::<mlua::Result<_>>()?,
                None => Vec::new(),
            };
            let pty = t.get::<Option<bool>>("pty")?.unwrap_or(false).then(|| {
                (t.get::<Option<u16>>("cols").ok().flatten().unwrap_or(80), t.get::<Option<u16>>("rows").ok().flatten().unwrap_or(24))
            });
            let spec = Spec { cmd: req(&t, "cmd")?, args: strings(t.get("args")?)?, cwd: t.get("cwd")?, env, pty };
            Proc::spawn(spec, &ctx(lua)).map_err(|e| mlua::Error::runtime(format!("couldn't start: {e}")))
        })?,
    )?;
    let h = host.clone();
    z.set(
        "open_external",
        lua.create_function(move |_, p: String| {
            let target = if p.contains("://") { p } else { vault_path(&h, &p).to_string_lossy().into_owned() };
            let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
            Ok(std::process::Command::new(opener).arg(target).spawn().is_ok())
        })?,
    )?;
    let h = host.clone();
    z.set("load_image", lua.create_function(move |lua, p: String| Ok(Image::load(vault_path(&h, &p), &ctx(lua))))?)?;
    z.set(
        "image",
        lua.create_function(|lua, (w, h, rgba): (usize, usize, mlua::LuaString)| Image::from_rgba(w, h, &rgba.as_bytes(), &ctx(lua)))?,
    )?;

    // print() goes to stderr with the plugin's name.
    let tag = id.to_string();
    z.set(
        "log",
        lua.create_function(move |_, args: mlua::Variadic<Value>| {
            let parts: Vec<String> = args.iter().map(|v| v.to_string().unwrap_or_else(|_| format!("{v:?}"))).collect();
            eprintln!("[{tag}] {}", parts.join("\t"));
            Ok(())
        })?,
    )?;
    let log: Function = z.get("log")?;
    lua.globals().set("print", log)?;
    lua.globals().set("zenne", z)?;

    // `require "x"` finds x.lua in the plugin's folder.
    let package: Table = lua.globals().get("package")?;
    let path: String = package.get("path")?;
    package.set("path", format!("{0}/?.lua;{0}/?/init.lua;{path}", dir.to_string_lossy()))?;
    Ok(())
}

fn cache_dir(id: &str) -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("zenne").join(id)
}

fn walk(dir: &Path, f: &mut dyn FnMut(&Path)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            walk(&p, f);
        } else {
            f(&p);
        }
    }
}
