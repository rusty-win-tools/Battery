//! Non-graphical adapter for the existing report collector.
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    fs::File,
    io::{Read, Write},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
};

const LIMIT: usize = 24 * 1024 * 1024;

fn decode(bytes: &[u8]) -> Result<String> {
    let le = bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0);
    if le || bytes.starts_with(&[0xfe, 0xff]) || bytes.first() == Some(&0) {
        let (pairs, rest) = bytes.as_chunks::<2>();
        ensure!(rest.is_empty(), "Truncated UTF-16 text");
        let words: Vec<_> = pairs
            .iter()
            .copied()
            .map(if le {
                u16::from_le_bytes
            } else {
                u16::from_be_bytes
            })
            .collect();
        return Ok(String::from_utf16(&words)?
            .trim_start_matches('\u{feff}')
            .to_owned());
    }
    Ok(std::str::from_utf8(bytes)
        .context("Use UTF-8 or UTF-16 text")?
        .trim_start_matches('\u{feff}')
        .to_owned())
}

pub fn read(path: &Path) -> Result<String> {
    let file =
        File::open(path).context("Cannot open this report. Check the location and permissions.")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular report file.");
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= LIMIT,
        "The report exceeds 24 MiB. Choose a shorter report."
    );
    decode(&bytes)
}

pub fn save_json(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "Choose a .json filename."
    );
    ensure!(
        bytes.len() <= LIMIT,
        "The export would exceed 24 MiB; nothing was written."
    );
    let mut pending =
        tempfile::NamedTempFile::new_in(path.parent().context("No destination folder")?)?;
    pending.write_all(bytes)?;
    pending.as_file().sync_all()?;
    if replace {
        pending.persist(path)
    } else {
        pending.persist_noclobber(path)
    }
    .map_err(|e| e.error)
    .context("Cannot save here. Check permissions or choose a different filename.")?;
    Ok(())
}

pub struct Work {
    started: Instant,
    phase: Mutex<String>,
    stopped: AtomicBool,
}

impl Default for Work {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            phase: Mutex::new("Asking Windows for a battery report…".into()),
            stopped: AtomicBool::new(false),
        }
    }
}

impl Work {
    pub fn cancel(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    pub fn phase(&self) -> String {
        format!(
            "{}   ·   {} s",
            self.phase.lock().unwrap(),
            self.started.elapsed().as_secs()
        )
    }

    pub fn step(&self, label: &str) -> Result<()> {
        ensure!(!self.cancelled(), "Generation cancelled.");
        ensure!(
            self.started.elapsed().as_secs() < 60,
            "Battery report timed out: {label}"
        );
        *self.phase.lock().unwrap() = label.to_owned();
        Ok(())
    }

    pub fn command(
        &self,
        tool: &'static str,
        args: &[&'static str],
        folder: Option<&Path>,
        seconds: u64,
    ) -> Result<()> {
        ensure!(!self.cancelled(), "Generation cancelled.");
        let mut buffer = [0u16; 32768];
        let count =
            unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        ensure!(
            (1..buffer.len()).contains(&count),
            "Cannot locate Windows system tools."
        );
        let system = PathBuf::from(OsString::from_wide(&buffer[..count]));
        let mut child = Command::new(system.join(tool))
            .args(args)
            .current_dir(folder.unwrap_or(&system))
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Cannot start {tool}. Check Windows application policy."))?;
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    ensure!(
                        status.success(),
                        "{tool} returned {status}. Check that Windows detects a battery."
                    );
                    return Ok(());
                }
                Ok(None) if !self.cancelled() && start.elapsed().as_secs() < seconds => {
                    thread::sleep(Duration::from_millis(50))
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    result?;
                    ensure!(!self.cancelled(), "Generation cancelled.");
                    bail!("{tool} timed out after {seconds} seconds. Try opening a saved report.");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_windows_xml_encodings_and_rejects_partial_code_units() {
        let input = "\u{feff}<BatteryReport/>";
        assert_eq!(
            decode(
                &input
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>()
            )
            .unwrap(),
            "<BatteryReport/>"
        );
        assert_eq!(
            decode(
                &input
                    .encode_utf16()
                    .flat_map(u16::to_be_bytes)
                    .collect::<Vec<_>>()
            )
            .unwrap(),
            "<BatteryReport/>"
        );
        assert!(decode(&[0xff, 0xfe, 1]).is_err());
    }
}
