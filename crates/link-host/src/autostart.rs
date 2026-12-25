//! Opens the app, hosting, when its user logs in to this computer.

use std::path::Path;

use anyhow::{Context, Result};

/// What the system runs at login.
const ARGS: [&str; 3] = ["gui", "--start-host", "--minimized"];

pub fn set_enabled(enabled: bool) -> Result<()> {
    if !enabled {
        return platform::disable();
    }
    let program = std::env::current_exe().context("cannot find out where this program is")?;
    platform::enable(&program)
}

/// Tells whether it is on. If so, the system gets the current place of this program, which may have
/// been moved or updated since.
pub fn refresh() -> bool {
    let enabled = platform::is_enabled();
    if enabled {
        if let Err(e) = set_enabled(true) {
            tracing::warn!("cannot update what runs at login: {e:#}");
        }
    }
    enabled
}

/// A file in a folder that the system reads at login.
#[cfg(not(windows))]
mod entry {
    use std::fs;
    use std::io::ErrorKind;
    use std::path::Path;

    use anyhow::Result;

    pub fn write(path: &Path, contents: &str) -> Result<()> {
        if fs::read_to_string(path).is_ok_and(|now| now == contents) {
            return Ok(());
        }
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        crate::config::write_atomic(path, contents, false)
    }

    pub fn remove(path: &Path) -> Result<()> {
        match fs::remove_file(path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::path::PathBuf;

    use crate::config::default_home_dir;

    fn path() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map_or_else(|| default_home_dir().join(".config"), PathBuf::from)
            .join("autostart/link-anything.desktop")
    }

    pub fn is_enabled() -> bool {
        std::fs::read_to_string(path()).is_ok_and(|entry| is_active(&entry))
    }

    /// The settings of a desktop turn an entry off with a line in it.
    pub fn is_active(entry: &str) -> bool {
        !entry.lines().any(|line| {
            matches!(
                line.trim(),
                "Hidden=true" | "X-GNOME-Autostart-enabled=false"
            )
        })
    }

    pub fn enable(program: &Path) -> Result<()> {
        entry::write(&path(), &contents(program))
    }

    pub fn disable() -> Result<()> {
        entry::remove(&path())
    }

    /// See "Desktop Entry Specification", "The Exec key": the value is a string, in which a backslash
    /// is written as two, and holds quoted arguments, in which some characters need a backslash.
    pub fn contents(program: &Path) -> String {
        let mut quoted = String::new();
        for c in program.to_string_lossy().chars() {
            match c {
                '"' | '`' | '$' => {
                    quoted.push_str("\\\\");
                    quoted.push(c);
                }
                '\\' => quoted.push_str("\\\\\\\\"),
                '%' => quoted.push_str("%%"),
                c => quoted.push(c),
            }
        }
        format!(
            "[Desktop Entry]\nType=Application\nName=Link Anything\nIcon=link-anything\n\
             Exec=\"{quoted}\" {}\n",
            ARGS.join(" ")
        )
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::path::PathBuf;

    use crate::config::default_home_dir;

    const LABEL: &str = "com.sayahlee.linkanything.host";

    fn path() -> PathBuf {
        default_home_dir().join(format!("Library/LaunchAgents/{LABEL}.plist"))
    }

    pub fn is_enabled() -> bool {
        path().exists()
    }

    pub fn enable(program: &Path) -> Result<()> {
        entry::write(&path(), &contents(program))
    }

    pub fn disable() -> Result<()> {
        entry::remove(&path())
    }

    pub fn contents(program: &Path) -> String {
        let program = program
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let arguments: String = std::iter::once(program.as_str())
            .chain(ARGS)
            .map(|arg| format!("    <string>{arg}</string>\n"))
            .collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{arguments}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
</dict>
</plist>
"#
        )
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
    };
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_ANY,
    };

    pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where the Task Manager notes which of the entries in `RUN` a person turned off.
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "Link Anything";

    pub fn is_enabled() -> bool {
        let turned_off = read(APPROVED, NAME)
            .and_then(|value| value.first().copied())
            .is_some_and(|first| first % 2 == 1);
        read(RUN, NAME).is_some() && !turned_off
    }

    pub fn enable(program: &Path) -> Result<()> {
        // A path on Windows cannot contain quotation marks.
        write(
            RUN,
            NAME,
            &format!("\"{}\" {}", program.display(), ARGS.join(" ")),
        )?;
        remove(APPROVED, NAME)
    }

    pub fn disable() -> Result<()> {
        remove(RUN, NAME)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn check(status: u32) -> Result<()> {
        if status == ERROR_SUCCESS {
            return Ok(());
        }
        Err(std::io::Error::from_raw_os_error(status as i32).into())
    }

    /// The bytes of a value, `None` if there is no such value.
    pub fn read(key: &str, name: &str) -> Option<Vec<u8>> {
        let mut value = vec![0u8; 4096];
        let mut size = value.len() as u32;
        // SAFETY: the names end with a zero, and `size` is the size of the buffer.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_ANY,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut size,
            )
        };
        value.truncate(size as usize);
        (status == ERROR_SUCCESS).then_some(value)
    }

    pub fn write(key: &str, name: &str, value: &str) -> Result<()> {
        let value = wide(value);
        // SAFETY: the names end with a zero, and the size is that of `value` in bytes.
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        })
    }

    pub fn remove(key: &str, name: &str) -> Result<()> {
        // SAFETY: the names end with a zero.
        let status = unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr())
        };
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(());
        }
        check(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn special_characters_in_the_path_are_escaped() {
        let entry = platform::contents(Path::new(r#"/opt/100% "my" $app\link anything"#));
        let exec = entry.lines().find(|l| l.starts_with("Exec=")).unwrap();
        assert_eq!(
            exec,
            r#"Exec="/opt/100%% \\"my\\" \\$app\\\\link anything" gui --start-host --minimized"#
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_entry_turned_off_in_the_desktop_settings_is_off() {
        let entry = platform::contents(Path::new("/usr/bin/link-anything"));
        assert!(platform::is_active(&entry));
        for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            assert!(!platform::is_active(&format!("{entry}{off}\n")));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn special_characters_in_the_path_are_escaped() {
        let plist = platform::contents(Path::new("/Applications/A & <B>/link-anything"));
        assert!(plist.contains("<string>/Applications/A &amp; &lt;B&gt;/link-anything</string>"));
        assert!(plist.contains("<string>--minimized</string>"));
    }

    #[cfg(windows)]
    #[test]
    fn registry_values_are_written_and_removed() {
        use platform::{read, remove, write, RUN};
        let name = "Link Anything (test)";
        remove(RUN, name).unwrap();
        assert_eq!(read(RUN, name), None);
        write(RUN, name, "ab").unwrap();
        assert_eq!(read(RUN, name).unwrap(), [b'a', 0, b'b', 0, 0, 0]);
        remove(RUN, name).unwrap();
        assert_eq!(read(RUN, name), None);
        remove(r"Software\No such key of Link Anything", name).unwrap();
    }
}
