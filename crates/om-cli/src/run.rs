//! `om run PROFILE -- COMMAND…`: use a profile while a game runs, then go
//! back (DISPLAY-MODES-PLAN §3). Made for a Steam launch option:
//! `"C:\…\om.exe" run cs2 -- %command%`, so the desktop size is in place
//! before the game opens its window.
//!
//! - With OpenMode running, the profile goes through the app like an app
//!   rule does (mouse, headset and monitors), and ends the same way.
//! - Without it, only the monitors switch, directly, and go back to Windows'
//!   saved layout when the game exits.

use om_core::{Desktop, Device};
use om_engine::profiles::{self, Profile};

pub const USAGE: &str = "\
om run PROFILE -- COMMAND [ARGS…]
                              Use PROFILE (id or name) while COMMAND runs, then
                              go back. Steam launch option:
                              \"C:\\…\\om.exe\" run cs2 -- %command%
";

pub fn run(args: &[String]) -> Result<(), String> {
    let split = args.iter().position(|a| a == "--");
    let (Some(name), Some(split)) = (args.first(), split) else {
        return Err(format!("usage: {USAGE}"));
    };
    let command = &args[split + 1..];
    if split != 1 || command.is_empty() {
        return Err(format!("usage: {USAGE}"));
    }
    let profile = find_profile(name)?;
    let undo = switch(&profile);

    // Ctrl+C reaches the game too; we stay to put things back after it.
    let _ = ctrlc::set_handler(|| {});
    let status = std::process::Command::new(&command[0])
        .args(&command[1..])
        .status();

    undo.run();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("`{}` exited with {s}", command[0])),
        Err(e) => Err(format!("can't start `{}`: {e}", command[0])),
    }
}

fn find_profile(name: &str) -> Result<Profile, String> {
    let dir = profiles::default_dir().ok_or("APPDATA isn't set")?;
    let (list, _) = profiles::list(&dir);
    list.into_iter()
        .find(|p| p.id.eq_ignore_ascii_case(name) || p.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("no profile `{name}` in {}", dir.display()))
}

/// How to go back once the command ends.
enum Undo {
    /// End the app's rule-style profile.
    App,
    /// Windows' saved layout (we changed monitors directly).
    Layout,
    Nothing,
}

impl Undo {
    fn run(self) {
        match self {
            Undo::App => {
                if let Err(e) = request(None) {
                    eprintln!("om run: couldn't switch back through the app: {e}");
                }
            }
            Undo::Layout => {
                #[cfg(windows)]
                {
                    use om_display::DisplayBackend;
                    if let Err(e) = om_display::WinDisplays::new().restore_layout() {
                        eprintln!(
                            "om run: couldn't put the monitors back ({e}); run `om displays restore`"
                        );
                    }
                }
            }
            Undo::Nothing => {}
        }
    }
}

/// Applies `p` through the app if it's running, else its monitor part
/// directly. Problems are reported, and the game starts anyway.
fn switch(p: &Profile) -> Undo {
    match request(Some(p.id.clone())) {
        Ok(()) => return Undo::App,
        Err(AppError::Refused(e)) => {
            eprintln!("om run: {e}");
            return Undo::App;
        }
        Err(AppError::NoApp) => {}
    }
    let changes = desktops(p);
    if changes.is_empty() {
        eprintln!(
            "om run: OpenMode isn't running, and `{}` sets no monitor",
            p.name
        );
        return Undo::Nothing;
    }
    eprintln!("om run: OpenMode isn't running: only the monitors switch");
    #[cfg(windows)]
    {
        use om_display::DisplayBackend;
        match om_display::WinDisplays::new().set_desktops(&changes) {
            Ok(()) => return Undo::Layout,
            Err(e) => eprintln!("om run: {e}"),
        }
    }
    Undo::Nothing
}

/// The profile's desktops for the monitors connected now, by GDI name.
fn desktops(p: &Profile) -> Vec<(String, Desktop)> {
    #[cfg(windows)]
    {
        let mut backend = om_display::WinDisplays::new();
        let Ok(list) = om_display::monitors(&mut backend) else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|m| {
                let info = m.info();
                let dp = p.devices.get(info.key.as_str()).or_else(|| {
                    p.devices
                        .values()
                        .find(|d| d.name.as_deref() == Some(info.name.as_str()))
                })?;
                let d = Desktop::from(dp.desktop?);
                if !d.listed_in(&m.monitor.modes) {
                    eprintln!("om run: {} doesn't offer {d}", info.name);
                    return None;
                }
                Some((m.monitor.gdi_name.clone(), d))
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        Vec::new()
    }
}

enum AppError {
    NoApp,
    Refused(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::NoApp => f.write_str("OpenMode isn't running"),
            AppError::Refused(e) => f.write_str(e),
        }
    }
}

/// `ApplyProfile { by_rule: true }` to the running app.
fn request(id: Option<String>) -> Result<(), AppError> {
    #[cfg(windows)]
    {
        use om_engine::ipc::pipe::Commands;
        use om_engine::ipc::{Reply, Request as Req};
        let mut c = Commands::connect().map_err(|_| AppError::NoApp)?;
        match c.request(&Req::ApplyProfile { id, by_rule: true }) {
            Ok(Reply::Error { message }) => Err(AppError::Refused(message)),
            Ok(_) => Ok(()),
            Err(e) => Err(AppError::Refused(e.to_string())),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err(AppError::NoApp)
    }
}
