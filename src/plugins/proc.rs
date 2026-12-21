//! Child processes for plugins: `zenne.spawn{...}`. Output is collected by reader threads
//! so Lua only ever does non-blocking reads; new output wakes the UI. With `pty = true`
//! the child gets a pseudo-terminal (for terminal emulators, REPLs, `less`...).

use mlua::{UserData, UserDataMethods};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

type Buf = Arc<Mutex<Vec<u8>>>;

pub struct Proc {
    child: Child,
    out: Buf,
    err: Buf,
    stdin: Option<Box<dyn Write>>,
    #[cfg(unix)]
    pty: Option<std::os::fd::OwnedFd>,
    code: Option<i32>,
}

pub struct Spec {
    pub cmd: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub pty: Option<(u16, u16)>,
}

fn reader(mut r: impl Read + Send + 'static, buf: Buf, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match r.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.lock().unwrap().extend_from_slice(&chunk[..n]);
                    ctx.request_repaint();
                }
            }
        }
        ctx.request_repaint();
    });
}

impl Proc {
    pub fn spawn(spec: Spec, ctx: &egui::Context) -> std::io::Result<Proc> {
        let mut cmd = Command::new(&spec.cmd);
        cmd.args(&spec.args);
        if let Some(d) = &spec.cwd {
            cmd.current_dir(d);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let (out, err): (Buf, Buf) = Default::default();
        #[cfg(unix)]
        if let Some((cols, rows)) = spec.pty {
            return Self::spawn_pty(cmd, cols, rows, out, err, ctx);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        reader(child.stdout.take().unwrap(), out.clone(), ctx.clone());
        reader(child.stderr.take().unwrap(), err.clone(), ctx.clone());
        let stdin = child.stdin.take().map(|s| Box::new(s) as Box<dyn Write>);
        Ok(Proc {
            child,
            out,
            err,
            stdin,
            #[cfg(unix)]
            pty: None,
            code: None,
        })
    }

    #[cfg(unix)]
    fn spawn_pty(mut cmd: Command, cols: u16, rows: u16, out: Buf, err: Buf, ctx: &egui::Context) -> std::io::Result<Proc> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        let (mut master, mut slave) = (0, 0);
        let ws = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: openpty writes two fds; we take ownership of both right away.
        let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null(), &ws) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        cmd.stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave))
            .env("TERM", "xterm-256color");
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        drop(cmd); // closes our copies of the slave end
        let read = std::fs::File::from(master.try_clone()?);
        reader(read, out.clone(), ctx.clone());
        let write = std::fs::File::from(master.try_clone()?);
        let _ = master.as_raw_fd();
        Ok(Proc { child, out, err, stdin: Some(Box::new(write)), pty: Some(master), code: None })
    }

    fn poll(&mut self) -> Option<i32> {
        if self.code.is_none()
            && let Ok(Some(st)) = self.child.try_wait()
        {
            self.code = Some(st.code().unwrap_or(-1));
        }
        self.code
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if self.poll().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn take(b: &Buf) -> Vec<u8> {
    std::mem::take(&mut *b.lock().unwrap())
}

impl UserData for Proc {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        // Output so far (removed from the buffer). "" when nothing new.
        m.add_method_mut("read", |lua, p, ()| lua.create_string(take(&p.out)));
        m.add_method_mut("read_err", |lua, p, ()| lua.create_string(take(&p.err)));
        m.add_method_mut("write", |_, p, s: mlua::LuaString| {
            let ok = p.stdin.as_mut().is_some_and(|w| w.write_all(&s.as_bytes()).and_then(|_| w.flush()).is_ok());
            Ok(ok)
        });
        m.add_method_mut("close_stdin", |_, p, ()| {
            p.stdin = None;
            Ok(())
        });
        m.add_method_mut("running", |_, p, ()| Ok(p.poll().is_none()));
        m.add_method_mut("exit_code", |_, p, ()| Ok(p.poll()));
        m.add_method_mut("kill", |_, p, ()| {
            let _ = p.child.kill();
            Ok(())
        });
        m.add_method("pid", |_, p, ()| Ok(p.child.id()));
        m.add_method_mut("resize", |_, p, (cols, rows): (u16, u16)| {
            #[cfg(unix)]
            if let Some(fd) = &p.pty {
                use std::os::fd::AsRawFd;
                let ws = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
                // SAFETY: TIOCSWINSZ reads a winsize from the pointer.
                unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSWINSZ as _, &ws) };
                return Ok(true);
            }
            let _ = (cols, rows);
            Ok(false)
        });
    }
}

/// `zenne.exec`: run to completion (blocking) and return (stdout, exit code, stderr).
pub fn exec(cmd: &str, args: &[String], cwd: Option<&str>) -> std::io::Result<(Vec<u8>, i32, Vec<u8>)> {
    let mut c = Command::new(cmd);
    c.args(args).stdin(Stdio::null());
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let o = c.output()?;
    Ok((o.stdout, o.status.code().unwrap_or(-1), o.stderr))
}
