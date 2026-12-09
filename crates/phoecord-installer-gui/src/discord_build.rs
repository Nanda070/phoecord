//! The supported Discord build in the window (task 2.4.22): which Phoenix build PhoeCord supports,
//! and a download of Discord's own package of it, run off the UI thread. The work is
//! `phoecord_installer::discord_build`; this module keeps the row's state and starts the jobs.
//!
//! `--dry-run` never reaches the network: the manifest is the compiled-in one and the download is
//! simulated (a few seconds of progress, then "staged"), so the row can be looked at anywhere.

use crate::backend::{Backend, Msg};
use phoecord_installer::discord_build::{self, Applied, Error, HttpRange, Progress, Release};
use phoecord_loader::supported::{Distro, Manifest};
use std::cmp::Ordering;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

/// Pause between tries of one range.
const RETRY_WAIT: Duration = Duration::from_secs(2);

/// What a job reports.
#[derive(Debug)]
pub enum Event {
    /// The manifest (fetched, else the compiled-in one), and a build already staged.
    Checked {
        manifest: Manifest,
        staged: Option<String>,
        partial: u64,
        /// The newest build on each of Discord's channels (2.4.30), or why it was not read.
        latest: Vec<(Release, Result<Distro, String>)>,
    },
    Progress(Progress),
    /// The download ended: the staged version, or why not.
    Staged(Result<String, Fail>),
    /// "Install now" ended.
    Applied(Result<Applied, String>),
    /// The builds kept beside the installed one (2.4.30), read again after a change, and what
    /// the change did when it failed.
    Beside {
        builds: Vec<(String, PathBuf)>,
        error: Option<String>,
    },
}

/// Why a download stopped, as the row words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    Cancelled,
    Network,
    Hash,
    DiskFull,
    Server,
    Refused,
    Other(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        match e {
            Error::Cancelled => Fail::Cancelled,
            Error::Network(_) => Fail::Network,
            Error::HashMismatch => Fail::Hash,
            Error::DiskFull => Fail::DiskFull,
            Error::Server(_) => Fail::Server,
            Error::Refused(_) => Fail::Refused,
            e @ (Error::Unpack(_) | Error::Io(_)) => Fail::Other(e.to_string()),
        }
    }
}

/// Where the row is.
#[derive(Clone, Debug, Default)]
pub enum Step {
    /// Not checked yet (no Phoenix found so far).
    #[default]
    Unchecked,
    Checking,
    /// Checked; nothing running.
    Idle,
    Downloading {
        done: u64,
        total: u64,
        /// Window time of the first byte of this run and the bytes there were then (a resumed
        /// download starts above zero), for the speed.
        started: Option<(f64, u64)>,
    },
    Unpacking,
    /// Downloaded and checked, waiting to go in. `running`: the last "Install now" found Discord
    /// running.
    Staged {
        version: String,
        running: bool,
    },
    Installing,
    Failed(Fail),
    InstallFailed(String),
}

/// The row's state, kept by the window.
#[derive(Default)]
pub struct State {
    pub step: Step,
    pub manifest: Option<Manifest>,
    /// Bytes of an earlier, unfinished download of the supported build.
    pub partial: u64,
    /// The newest build on each of Discord's channels (2.4.30), for the build picker.
    pub latest: Vec<(Release, Result<Distro, String>)>,
    /// The builds kept beside the installed one, `(version, executable)` (2.4.30).
    pub beside: Vec<(String, PathBuf)>,
    /// Why the last change to them failed.
    pub beside_error: Option<String>,
    /// Whether they were read once for this window.
    pub beside_read: bool,
    /// `--dry-run`: the Windows entries stand in on any OS, so the row can be looked at.
    dry: bool,
    cancel: Arc<AtomicBool>,
}

/// Whether the compiled-in signature table of `version` names every hook the fullest table does.
pub fn hooks_complete(version: &str) -> bool {
    static SET: std::sync::OnceLock<phoecord_loader::signatures::SignatureSet> =
        std::sync::OnceLock::new();
    let set = SET.get_or_init(|| {
        phoecord_loader::signatures::SignatureSet::parse(phoecord_loader::signatures::BUILTIN)
            .unwrap_or_default()
    });
    set.missing_for(version).is_some_and(|m| m.is_empty())
}

/// Whether PhoeCord has a signature table for `version` (2.4.30): a build without one starts
/// gate-only (`[phoenix] gate_only = "auto"`).
pub fn has_table(version: &str) -> bool {
    static SET: std::sync::OnceLock<phoecord_loader::signatures::SignatureSet> =
        std::sync::OnceLock::new();
    let set = SET.get_or_init(|| {
        phoecord_loader::signatures::SignatureSet::parse(phoecord_loader::signatures::BUILTIN)
            .unwrap_or_default()
    });
    set.builds().any(|(key, count)| {
        count > 0
            && key
                .split('+')
                .next()
                .is_some_and(|k| discord_build::same_build(k, version))
    })
}

/// How the installed build compares with the supported one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Supported,
    /// The build is the listed one, but PhoeCord's signature table for it lacks hooks (or does
    /// not exist), so "checked on this build" would be untrue; some features stay off.
    Partial,
    Older,
    Newer,
    /// The installed version could not be read, or nothing is listed for this OS.
    Unknown,
}

impl State {
    pub fn new(dry: bool) -> State {
        State {
            dry,
            ..State::default()
        }
    }

    pub fn supported(&self) -> Option<&str> {
        let m = self.manifest.as_ref()?;
        m.supported().or_else(|| {
            self.dry
                .then(|| m.desktop.get("windows").map(String::as_str))
                .flatten()
        })
    }

    /// Discord's package for this system.
    pub fn distro(&self) -> Option<&Distro> {
        let m = self.manifest.as_ref()?;
        m.distro()
            .or_else(|| self.dry.then(|| m.distros.get("windows-x86_64")).flatten())
    }

    pub fn verdict(&self, installed: Option<&str>) -> Verdict {
        match (installed, self.supported()) {
            (Some(i), Some(s)) => match phoecord_loader::supported::compare(i, s) {
                Some(Ordering::Equal) if hooks_complete(i) => Verdict::Supported,
                Some(Ordering::Equal) => Verdict::Partial,
                Some(Ordering::Less) => Verdict::Older,
                Some(Ordering::Greater) => Verdict::Newer,
                None => Verdict::Unknown,
            },
            _ => Verdict::Unknown,
        }
    }

    /// Something runs that must not be started twice.
    pub fn busy(&self) -> bool {
        matches!(
            self.step,
            Step::Checking | Step::Downloading { .. } | Step::Unpacking | Step::Installing
        )
    }

    /// Read the manifest and what is staged, once per window unless `again`.
    pub fn check(&mut self, backend: &Backend, again: bool) {
        if self.busy() || (!again && !matches!(self.step, Step::Unchecked)) {
            return;
        }
        self.step = Step::Checking;
        let mode = backend.mode.clone();
        backend.spawn_job("discord-build-check", move || {
            let manifest = if mode.is_dry() {
                Manifest::builtin()
            } else {
                discord_build::manifest(&HttpRange).0
            };
            let data = mode.paths().data;
            let staged = discord_build::staged(&data).map(|(v, _)| v);
            let partial = manifest
                .distro()
                .map_or(0, |d| discord_build::partial_bytes(&data, &d.version));
            // Stable has no Phoenix yet (Discord's API answers 500 for it): left out quietly.
            let latest = if mode.is_dry() || !cfg!(windows) {
                Vec::new()
            } else {
                Release::ALL
                    .into_iter()
                    .map(|r| {
                        (
                            r,
                            discord_build::latest(&HttpRange, r).map_err(|e| format!("{e:#}")),
                        )
                    })
                    .filter(|(r, l)| *r != Release::Stable || l.is_ok())
                    .collect()
            };
            Some(Msg::DiscordBuild(Event::Checked {
                manifest,
                staged,
                partial,
                latest,
            }))
        });
    }

    /// Download and stage the supported build.
    pub fn download(&mut self, backend: &Backend) {
        let Some(distro) = self.distro().cloned() else {
            return;
        };
        self.download_distro(backend, distro, false);
    }

    /// Download and stage `distro`. `chosen` (the build picker, 2.4.30): it then goes in over any
    /// installed build, a newer one too.
    pub fn download_distro(&mut self, backend: &Backend, distro: Distro, chosen: bool) {
        self.download_to(backend, distro, chosen, None);
    }

    /// Download `distro` and keep it beside the installed Phoenix in `app` (2.4.30): nothing is
    /// replaced, and the launcher starts either build.
    pub fn download_beside(&mut self, backend: &Backend, distro: Distro, app: PathBuf) {
        self.download_to(backend, distro, false, Some(app));
    }

    /// Re-reads the builds kept beside `app`.
    pub fn refresh_beside(&self, backend: &Backend, app: PathBuf) {
        backend.spawn_job("discord-build-beside", move || {
            Some(Msg::DiscordBuild(Event::Beside {
                builds: discord_build::beside_builds(&app),
                error: None,
            }))
        });
    }

    /// Removes the build `version` kept beside `app`.
    pub fn remove_beside(&self, backend: &Backend, app: PathBuf, version: String) {
        backend.spawn_job("discord-build-remove", move || {
            let error = discord_build::remove_beside(&app, &version)
                .err()
                .map(|e| format!("{e:#}"));
            Some(Msg::DiscordBuild(Event::Beside {
                builds: discord_build::beside_builds(&app),
                error,
            }))
        });
    }

    fn download_to(
        &mut self,
        backend: &Backend,
        distro: Distro,
        chosen: bool,
        beside: Option<PathBuf>,
    ) {
        if self.busy() {
            return;
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        self.step = Step::Downloading {
            done: self.partial,
            total: distro.size,
            started: None,
        };
        let cancel = self.cancel.clone();
        let mode = backend.mode.clone();
        let b = backend.clone();
        backend.spawn_job("discord-build-download", move || {
            let mut report = |p: Progress| b.send(Msg::DiscordBuild(Event::Progress(p)));
            let r = if mode.is_dry() {
                simulate(&distro, &cancel, &mut report)
            } else {
                discord_build::stage(
                    &HttpRange,
                    &distro,
                    &mode.paths().data,
                    &cancel,
                    RETRY_WAIT,
                    &mut report,
                )
                .map(|_| distro.version.clone())
                .map_err(Fail::from)
                .and_then(|v| {
                    if chosen {
                        discord_build::mark_chosen(&mode.paths().data, &v)
                            .map_err(|e| Fail::Other(e.to_string()))?;
                    }
                    Ok(v)
                })
            };
            // Kept beside the installed build: moved next to it now, and the list read again.
            if let (Ok(_), Some(app)) = (&r, &beside)
                && !mode.is_dry()
            {
                let moved = discord_build::install_beside(&mode.paths().data, app)
                    .map_err(|e| format!("{e:#}"));
                b.send(Msg::DiscordBuild(Event::Beside {
                    builds: discord_build::beside_builds(app),
                    error: moved.err(),
                }));
                return Some(Msg::DiscordBuild(Event::Applied(Ok(Applied::Nothing))));
            }
            Some(Msg::DiscordBuild(Event::Staged(r)))
        });
    }

    pub fn cancel(&self) {
        self.cancel.store(true, AtomicOrdering::Relaxed);
    }

    /// Move the staged build into Phoenix's folder now (Discord must be closed).
    pub fn install(&mut self, backend: &Backend, app: PathBuf) {
        if self.busy() {
            return;
        }
        self.step = Step::Installing;
        let mode = backend.mode.clone();
        backend.spawn_job("discord-build-install", move || {
            let data = mode.paths().data;
            let r = if mode.is_dry() {
                std::thread::sleep(Duration::from_millis(600));
                Ok(discord_build::staged(&data)
                    .map_or(Applied::Installed("0.1.0.2498".into()), |(v, _)| {
                        Applied::Installed(v)
                    }))
            } else {
                discord_build::apply(&data, &app).map_err(|e| format!("{e:#}"))
            };
            Some(Msg::DiscordBuild(Event::Applied(r)))
        });
    }

    /// Fold a job's event in; returns the version just installed, for a toast.
    pub fn handle(&mut self, e: Event, now: f64) -> Option<String> {
        match e {
            Event::Checked {
                manifest,
                staged,
                partial,
                latest,
            } => {
                self.manifest = Some(manifest);
                self.partial = partial;
                self.latest = latest;
                self.step = match staged {
                    Some(version) => Step::Staged {
                        version,
                        running: false,
                    },
                    None => Step::Idle,
                };
            }
            Event::Progress(Progress::Downloading { done, total }) => {
                if let Step::Downloading { started, .. } = &self.step {
                    let started = started.or(Some((now, done)));
                    self.step = Step::Downloading {
                        done,
                        total,
                        started,
                    };
                }
            }
            Event::Progress(Progress::Unpacking) => self.step = Step::Unpacking,
            Event::Staged(Ok(version)) => {
                self.partial = 0;
                self.step = Step::Staged {
                    version,
                    running: false,
                };
            }
            Event::Staged(Err(f)) => {
                // A cancel or network drop mid-download keeps the bytes so far: the button
                // offers to resume. A hash mismatch deletes the `.part` (nothing to resume), and
                // so does any failure once the download itself is done (unpacking): `self.step`
                // is past `Downloading` by then, and leaving `self.partial` at its last download
                // value would offer to "resume" a file that is no longer on disk.
                self.partial = match &self.step {
                    Step::Downloading { done, .. } if f != Fail::Hash => *done,
                    _ => 0,
                };
                self.step = if f == Fail::Cancelled {
                    Step::Idle
                } else {
                    Step::Failed(f)
                };
            }
            Event::Applied(Ok(Applied::Installed(v))) => {
                self.step = Step::Idle;
                return Some(v);
            }
            Event::Applied(Ok(Applied::Running(version))) => {
                self.step = Step::Staged {
                    version,
                    running: true,
                }
            }
            Event::Applied(Ok(Applied::Nothing | Applied::Kept(_))) => self.step = Step::Idle,
            Event::Applied(Err(why)) => self.step = Step::InstallFailed(why),
            Event::Beside { builds, error } => {
                self.beside = builds;
                self.beside_error = error;
            }
        }
        None
    }
}

/// `--dry-run`: progress over about three seconds, then a staged build, nothing written outside
/// the sandbox and nothing downloaded.
fn simulate(
    distro: &Distro,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(Progress),
) -> Result<String, Fail> {
    let steps = 60;
    for i in 1..=steps {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Err(Fail::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(50));
        report(Progress::Downloading {
            done: distro.size * i / steps,
            total: distro.size,
        });
    }
    report(Progress::Unpacking);
    std::thread::sleep(Duration::from_millis(700));
    Ok(distro.version.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(s: &mut State) {
        let mut m = Manifest::builtin();
        m.desktop
            .insert(phoecord_loader::supported::OS.into(), "0.1.0.2498".into());
        s.handle(
            Event::Checked {
                manifest: m,
                staged: None,
                partial: 0,
                latest: Vec::new(),
            },
            0.0,
        );
    }

    /// The listed build must have a table at all: the Install tab and the loader read the same
    /// build from two files and used to disagree (2498 listed, no table).
    #[test]
    fn the_listed_build_has_a_signature_table() {
        // Every OS's listed build, not only this one's: the manifest lists Windows alone, so
        // `supported()` is `None` on Linux and macOS.
        let m = phoecord_loader::supported::Manifest::builtin();
        assert!(!m.desktop.is_empty());
        let set =
            phoecord_loader::signatures::SignatureSet::parse(phoecord_loader::signatures::BUILTIN)
                .unwrap();
        for v in m.desktop.values() {
            assert!(
                set.missing_for(v).is_some(),
                "no table for the listed build {v}"
            );
        }
    }

    #[test]
    fn the_supported_build_has_a_table_and_a_new_one_does_not() {
        assert!(has_table("0.1.0.2498"));
        assert!(!has_table("2.0.101081"));
    }

    #[test]
    fn verdicts() {
        let mut s = State::default();
        assert_eq!(s.verdict(Some("0.1.0.2498")), Verdict::Unknown);
        checked(&mut s);
        let listed = if hooks_complete("0.1.0.2498") {
            Verdict::Supported
        } else {
            Verdict::Partial
        };
        assert_eq!(s.verdict(Some("0.1.0.2498")), listed);
        assert_eq!(s.verdict(Some("0.1.0.2208")), Verdict::Older);
        assert_eq!(s.verdict(Some("0.1.1.0")), Verdict::Newer);
        assert_eq!(s.verdict(None), Verdict::Unknown);
        assert_eq!(s.verdict(Some("dev")), Verdict::Unknown);
    }

    #[test]
    fn a_cancel_keeps_the_bytes_and_a_bad_hash_drops_them() {
        let mut s = State::default();
        checked(&mut s);
        s.step = Step::Downloading {
            done: 0,
            total: 100,
            started: None,
        };
        s.handle(
            Event::Progress(Progress::Downloading {
                done: 40,
                total: 100,
            }),
            5.0,
        );
        assert!(matches!(
            s.step,
            Step::Downloading {
                done: 40,
                started: Some((5.0, 40)),
                ..
            }
        ));
        s.handle(Event::Staged(Err(Fail::Cancelled)), 6.0);
        assert!(matches!(s.step, Step::Idle));
        assert_eq!(s.partial, 40);
        s.step = Step::Downloading {
            done: 100,
            total: 100,
            started: None,
        };
        s.handle(Event::Staged(Err(Fail::Hash)), 7.0);
        assert_eq!(s.step_fail(), Some(Fail::Hash));
        assert_eq!(s.partial, 0);

        // A failure once the download itself finished (unpacking) leaves nothing on disk to
        // resume from, even though `self.partial` was last set to a real download's bytes.
        s.partial = 100;
        s.step = Step::Unpacking;
        s.handle(Event::Staged(Err(Fail::Other("bad tar".into()))), 8.0);
        assert_eq!(s.step_fail(), Some(Fail::Other("bad tar".into())));
        assert_eq!(s.partial, 0);
    }

    #[test]
    fn install_now_while_discord_runs_waits() {
        let mut s = State::default();
        s.handle(
            Event::Applied(Ok(Applied::Running("0.1.0.2498".into()))),
            0.0,
        );
        assert!(matches!(s.step, Step::Staged { running: true, .. }));
        assert_eq!(
            s.handle(
                Event::Applied(Ok(Applied::Installed("0.1.0.2498".into()))),
                0.0
            ),
            Some("0.1.0.2498".into())
        );
        assert!(!s.busy());
    }

    impl State {
        fn step_fail(&self) -> Option<Fail> {
            match &self.step {
                Step::Failed(f) => Some(f.clone()),
                _ => None,
            }
        }
    }
}
