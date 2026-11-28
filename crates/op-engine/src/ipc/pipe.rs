//! Named pipes for the IPC (Windows). Names include the user name so two
//! signed-in users don't collide; remote clients are rejected.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, PIPE_ACCESS_OUTBOUND,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};

use super::{Event, PROTOCOL_VERSION, Reply, Request, from_line, handle, to_line};
use crate::{Engine, Snapshot};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `(events, commands)` pipe names for the current user.
pub fn names() -> (String, String) {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_else(|_| "user".into())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    (
        format!(r"\\.\pipe\open-peripherals-{user}-events"),
        format!(r"\\.\pipe\open-peripherals-{user}-commands"),
    )
}

fn create(name: &str, outbound_only: bool) -> io::Result<HANDLE> {
    let n = wide(name);
    let access = if outbound_only {
        PIPE_ACCESS_OUTBOUND
    } else {
        PIPE_ACCESS_DUPLEX
    };
    // SAFETY: valid NUL-terminated name; null security attributes = default DACL.
    let h = unsafe {
        CreateNamedPipeW(
            n.as_ptr(),
            access,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            std::ptr::null(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(h)
    }
}

/// Blocks until a client connects to `h`.
fn accept(h: HANDLE) -> bool {
    // SAFETY: valid pipe handle; synchronous connect.
    let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0;
    // SAFETY: plain call right after ConnectNamedPipe.
    ok || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED
}

/// Takes ownership of a connected pipe handle.
fn file(h: HANDLE) -> File {
    // SAFETY: `h` is a valid handle we own; File closes it on drop.
    unsafe { File::from_raw_handle(h) }
}

/// Serves the events and commands pipes until the process exits. Each
/// client gets its own threads; a client going away just ends them.
pub fn serve(engine: Arc<Engine>) {
    let (events_name, commands_name) = names();
    // The latest snapshot, for mapping setting names back to their ids.
    let latest: Arc<Mutex<Option<Arc<Snapshot>>>> = Arc::new(Mutex::new(None));
    {
        let (rx, latest) = (engine.subscribe(), Arc::clone(&latest));
        std::thread::Builder::new()
            .name("ipc-latest".into())
            .spawn(move || {
                while let Ok(s) = rx.recv() {
                    if let Ok(mut l) = latest.lock() {
                        *l = Some(s);
                    }
                }
            })
            .ok();
    }

    let eng = Arc::clone(&engine);
    std::thread::Builder::new()
        .name("ipc-events".into())
        .spawn(move || {
            while let Ok(h) = create(&events_name, true) {
                if !accept(h) {
                    drop(file(h));
                    continue;
                }
                let rx = eng.subscribe();
                let mut f = file(h);
                std::thread::spawn(move || {
                    let hello = Event::Hello {
                        protocol: PROTOCOL_VERSION,
                        app_version: env!("CARGO_PKG_VERSION").into(),
                    };
                    if writeln!(f, "{}", to_line(&hello)).is_err() {
                        return;
                    }
                    while let Ok(s) = rx.recv() {
                        if writeln!(f, "{}", to_line(&Event::snapshot(&s)))
                            .and_then(|()| f.flush())
                            .is_err()
                        {
                            return; // client gone
                        }
                    }
                });
            }
        })
        .ok();

    std::thread::Builder::new()
        .name("ipc-commands".into())
        .spawn(move || {
            while let Ok(h) = create(&commands_name, false) {
                if !accept(h) {
                    drop(file(h));
                    continue;
                }
                let (engine, latest) = (Arc::clone(&engine), Arc::clone(&latest));
                let mut out = file(h);
                std::thread::spawn(move || {
                    let Ok(input) = out.try_clone() else { return };
                    for line in BufReader::new(input).lines() {
                        let Ok(line) = line else { return };
                        let reply = match from_line::<Request>(&line) {
                            Some(req) => {
                                let snap = latest.lock().ok().and_then(|l| l.clone());
                                handle(&engine, snap.as_deref(), req)
                            }
                            None => Reply::Error {
                                message: "bad request".into(),
                            },
                        };
                        if writeln!(out, "{}", to_line(&reply))
                            .and_then(|()| out.flush())
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        })
        .ok();
}

fn open(name: &str, write: bool) -> io::Result<File> {
    let n = wide(name);
    for _ in 0..5 {
        let access = if write {
            GENERIC_READ | GENERIC_WRITE
        } else {
            GENERIC_READ
        };
        // SAFETY: valid name; opening an existing pipe.
        let h = unsafe {
            CreateFileW(
                n.as_ptr(),
                access,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            return Ok(file(h));
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
            return Err(err);
        }
        // SAFETY: valid name.
        unsafe { WaitNamedPipeW(n.as_ptr(), 2000) };
    }
    Err(io::Error::other("pipe busy"))
}

/// Reads [`Event`]s from the running app.
pub struct Events(BufReader<File>);

impl Events {
    pub fn connect() -> io::Result<Self> {
        Ok(Self(BufReader::new(open(&names().0, false)?)))
    }

    /// The next event; `Ok(None)` when the app closed the pipe.
    pub fn read_event(&mut self) -> io::Result<Option<Event>> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.0.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            if let Some(e) = from_line(&line) {
                return Ok(Some(e));
            }
        }
    }
}

/// Sends [`Request`]s to the running app.
pub struct Commands {
    out: File,
    input: BufReader<File>,
}

impl Commands {
    pub fn connect() -> io::Result<Self> {
        let out = open(&names().1, true)?;
        let input = BufReader::new(out.try_clone()?);
        Ok(Self { out, input })
    }

    pub fn request(&mut self, r: &Request) -> io::Result<Reply> {
        writeln!(self.out, "{}", to_line(r))?;
        self.out.flush()?;
        let mut line = String::new();
        if self.input.read_line(&mut line)? == 0 {
            return Err(io::Error::other("the app closed the pipe"));
        }
        from_line(&line).ok_or_else(|| io::Error::other("bad reply"))
    }
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Events")
    }
}

impl std::fmt::Debug for Commands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Commands")
    }
}
