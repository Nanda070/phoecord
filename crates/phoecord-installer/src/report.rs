//! "Collect logs": one zip with what is needed to fix a tester's problem, every text in it passed
//! through [`Redactor`]. Nothing is sent anywhere; the user hands the file over.
//!
//! Only named files go in. Never: keys and tokens (`ca.key`, `dev-token`), the message logger's
//! file, plugin settings, themes.

use crate::redact::Redactor;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The newest part of a log that goes in.
const TAIL: usize = 4 * 1024 * 1024;
/// Crash reports: how many, and how old at most.
const CRASHES: usize = 3;
const CRASH_AGE: Duration = Duration::from_secs(14 * 24 * 3600);

/// Files of the data folder that go in, when they are there.
const FILES: &[&str] = &[
    "loader.log",
    "proxy.log.old",
    "proxy.log",
    "launch.log",
    "phoecord.log",
    "install.log",
    "locators.json",
    "plugins/quest_master/questmaster.log",
];

/// Where the report's content comes from.
pub struct Sources {
    pub data: PathBuf,
    pub config: PathBuf,
    pub home: Option<PathBuf>,
    /// `~/Library/Logs/DiagnosticReports` on macOS.
    pub crashes: Option<PathBuf>,
    /// `(name, value)` lines for `info.txt`.
    pub info: Vec<(String, String)>,
    pub user: Option<String>,
    pub host: Option<String>,
}

impl Sources {
    /// This machine's, for the data folder and config of this run.
    pub fn this_machine(data: PathBuf, config: PathBuf) -> Sources {
        let home = dirs::home_dir();
        let output = |program: &str, args: &[&str]| {
            std::process::Command::new(program)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let mut info = vec![
            (
                "phoecord".to_string(),
                crate::update::current_version().to_string(),
            ),
            (
                "os".to_string(),
                format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            ),
        ];
        if cfg!(target_os = "macos")
            && let Some(v) = output("/usr/bin/sw_vers", &["-productVersion"])
        {
            info.push(("macos".into(), v));
        }
        Sources {
            crashes: home
                .as_ref()
                .filter(|_| cfg!(target_os = "macos"))
                .map(|h| h.join("Library/Logs/DiagnosticReports")),
            user: std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .ok(),
            host: if cfg!(target_os = "macos") {
                output("/usr/sbin/scutil", &["--get", "LocalHostName"])
            } else {
                None
            },
            data,
            config,
            home,
            info,
        }
    }
}

/// The end of the file, from a line's start, at most `max` bytes.
fn tail(path: &Path, max: usize) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let from = len.saturating_sub(max as u64);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    f.take(max as u64).read_to_end(&mut bytes).ok()?;
    if from > 0 {
        let cut = bytes.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
        bytes.drain(..cut);
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Which plugins are on and how Discord is run; no plugin settings, they hold the user's own texts
/// and lists.
fn config_summary(path: &Path) -> String {
    let Some(table) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
    else {
        return "config.toml is missing or cannot be read\n".into();
    };
    let mut out = String::new();
    if let Some(v) = table.get("listen") {
        out += &format!("listen = {v}\n");
    }
    out += &format!("upstream proxy set: {}\n", table.contains_key("upstream"));
    if let Some(v) = table.get("phoenix") {
        out += &format!("phoenix = {v}\n");
    }
    out += "plugins on:\n";
    if let Some(plugins) = table.get("plugins").and_then(|p| p.as_table()) {
        for (id, settings) in plugins {
            if settings.get("enabled").and_then(|e| e.as_bool()) == Some(true) {
                out += &format!("  {id}\n");
            }
        }
    }
    out
}

/// The newest crash reports of a Discord that had PhoeCord's loader in it, or of PhoeCord itself.
fn crash_reports(dir: &Path, now: SystemTime) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let lower = name.to_ascii_lowercase();
            let ours = lower.starts_with("discord") || lower.starts_with("phoecord");
            let at = e.metadata().ok()?.modified().ok()?;
            let fresh = now.duration_since(at).map_or(true, |age| age <= CRASH_AGE);
            (ours && lower.ends_with(".ips") && fresh).then(|| (at, name, e.path()))
        })
        .collect();
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found
        .into_iter()
        .filter_map(|(_, name, path)| Some((name, tail(&path, TAIL)?)))
        .filter(|(_, text)| text.to_ascii_lowercase().contains("phoecord"))
        .take(CRASHES)
        .collect()
}

/// Writes the report's files, masked, into `dir` (made here).
pub fn stage(src: &Sources, dir: &Path, now: SystemTime) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let home = src.home.as_ref().and_then(|h| h.to_str());
    let mut red = Redactor::new(home, src.user.as_deref(), src.host.as_deref());
    let mut put = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, red.redact(text))
            .with_context(|| format!("writing {}", path.display()))
    };
    let mut info: String = src
        .info
        .iter()
        .map(|(k, v)| format!("{k}: {v}\n"))
        .collect();
    info += &format!(
        "verbose logs: {}\n",
        phoecord_core::verbose::is_on(&src.data)
    );
    put("info.txt", &info)?;
    put("config-summary.txt", &config_summary(&src.config))?;
    for name in FILES {
        if let Some(text) = tail(&src.data.join(name), TAIL) {
            put(name.rsplit('/').next().unwrap_or(name), &text)?;
        }
    }
    if let Some(crashes) = &src.crashes {
        for (name, text) in crash_reports(crashes, now) {
            put(&format!("crash-{name}"), &text)?;
        }
    }
    Ok(())
}

/// `phoecord-logs-<time>.zip` in `out`, made with macOS's `ditto`.
pub fn collect(src: &Sources, out: &Path) -> Result<PathBuf> {
    if !cfg!(target_os = "macos") {
        bail!("collecting logs into a zip is macOS only for now");
    }
    let now = SystemTime::now();
    let t = time::OffsetDateTime::from(now);
    let name = format!(
        "phoecord-logs-{:04}-{:02}-{:02}-{:02}{:02}{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    let work = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    let stage_dir = work.join(&name);
    let zip = out.join(format!("{name}.zip"));
    let result = stage(src, &stage_dir, now).and_then(|()| {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        let status = std::process::Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--norsrc", "--keepParent"])
            .arg(&stage_dir)
            .arg(&zip)
            .status()
            .context("starting ditto")?;
        if !status.success() {
            bail!("ditto could not write {}", zip.display());
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&work);
    result.map(|()| zip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn sources(root: &Path) -> Sources {
        Sources {
            data: root.join("data"),
            config: root.join("config.toml"),
            home: Some(root.to_path_buf()),
            crashes: Some(root.join("crashes")),
            info: vec![("phoecord".into(), "1.0.0".into())],
            user: None,
            host: None,
        }
    }

    #[test]
    fn only_the_named_files_go_in_and_they_are_masked() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        write(&root.join("data/loader.log"), "mail me@example.com\n");
        write(&root.join("data/dev-token"), "secret");
        write(&root.join("data/ca.key"), "key");
        write(
            &root.join("data/plugins/message_logger/messages.jsonl"),
            "hi",
        );
        write(
            &root.join("data/plugins/quest_master/questmaster.log"),
            "q\n",
        );
        write(
            &root.join("config.toml"),
            "upstream = \"socks5://h:1\"\n[plugins.text_replace]\nenabled = true\nrules = \"mine\"\n",
        );
        write(
            &root.join("crashes/Discord-1.ips"),
            "libphoecord_loader.dylib",
        );
        write(&root.join("crashes/Discord-2.ips"), "a plain Discord crash");
        write(&root.join("crashes/Safari-1.ips"), "phoecord");
        let out = root.join("out");
        stage(&sources(root), &out, SystemTime::now()).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "config-summary.txt",
                "crash-Discord-1.ips",
                "info.txt",
                "loader.log",
                "questmaster.log"
            ]
        );
        let read = |n: &str| std::fs::read_to_string(out.join(n)).unwrap();
        assert_eq!(read("loader.log"), "mail <email>\n");
        let config = read("config-summary.txt");
        assert!(config.contains("text_replace") && config.contains("upstream proxy set: true"));
        assert!(!config.contains("mine") && !config.contains("socks5"));
    }

    #[test]
    fn a_long_log_keeps_its_end_from_a_whole_line() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("l");
        write(&p, "first\nsecond\nthird\n");
        assert_eq!(tail(&p, 9).unwrap(), "third\n");
        assert_eq!(tail(&p, 100).unwrap(), "first\nsecond\nthird\n");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_zip_comes_out() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("data/loader.log"), "x\n");
        let zip = collect(&sources(t.path()), &t.path().join("Downloads")).unwrap();
        assert!(zip.metadata().unwrap().len() > 0);
    }
}
