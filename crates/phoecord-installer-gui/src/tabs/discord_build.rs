//! The Install tab's Discord build row (task 2.4.22): the installed Phoenix build next to the one
//! PhoeCord supports, a warning when they differ, and the download of Discord's own package with
//! its progress, cancel and the "install" step. State and jobs: `crate::discord_build`.

use crate::app::{App, button_row};
use crate::discord_build::{Fail, Step, Verdict};
use crate::motion::{self, dur};
use crate::theme::{self, color};
use crate::widgets::{self, Button, Kind, Tone};
use eframe::egui::{self, Id, Rect, Sense, vec2};
use egui_phosphor::regular as icon;
use phoecord_installer::discover::Client;

const MB: f64 = 1_048_576.0;

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / MB)
}

impl App {
    pub(crate) fn discord_build_row(&mut self, ui: &mut egui::Ui, phoenix: &Client) {
        let installed = phoenix.version.as_deref();
        let verdict = self.discord.verdict(installed);
        let step = self.discord.step.clone();
        let supported = self.discord.supported().map(str::to_string);
        let (pill, tone) = match (&step, verdict) {
            (Step::Unchecked | Step::Checking, _) => ("gui-dbuild-pill-checking", Tone::Neutral),
            (Step::Staged { .. } | Step::Installing, _) => ("gui-dbuild-pill-ready", Tone::Neutral),
            (_, Verdict::Supported) => ("gui-dbuild-pill-ok", Tone::Ok),
            (_, Verdict::Partial) => ("gui-dbuild-pill-partial", Tone::Warn),
            (_, Verdict::Older) => ("gui-dbuild-pill-older", Tone::Warn),
            (_, Verdict::Newer) => ("gui-dbuild-pill-newer", Tone::Warn),
            (_, Verdict::Unknown) => ("gui-dbuild-pill-unknown", Tone::Neutral),
        };
        let unknown = self.tr.t("gui-dbuild-unknown-version");
        egui::Frame::new()
            .fill(color::SURFACE)
            .stroke(theme::stroke(1.0, color::LINE))
            .corner_radius(theme::radius(theme::R_TILE))
            .inner_margin(egui::Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    widgets::text(
                        ui,
                        self.tr.t("gui-dbuild-title"),
                        theme::semibold(theme::T_BODY),
                        color::TEXT,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        widgets::pill(ui, Id::new("dbuild-pill"), &self.tr.t(pill), tone);
                    });
                });
                widgets::text(
                    ui,
                    self.tr.f(
                        "gui-dbuild-versions",
                        &[
                            ("installed", installed.unwrap_or(&unknown)),
                            ("supported", supported.as_deref().unwrap_or(&unknown)),
                        ],
                    ),
                    theme::regular(theme::T_CAPTION),
                    color::MUTED,
                );
                ui.add_space(theme::S3);
                self.discord_build_body(ui, phoenix, verdict, &step, supported.as_deref());
                if matches!(step, Step::Idle | Step::Failed(_) | Step::InstallFailed(_)) {
                    self.discord_build_picker(ui, phoenix, verdict, supported.as_deref());
                }
            });
    }

    /// The build picker (2.4.30): going back to the supported build from a newer one, and the
    /// newest build on each of Discord's channels, each marked with whether PhoeCord has a
    /// signature table for it (else it starts gate-only).
    fn discord_build_picker(
        &mut self,
        ui: &mut egui::Ui,
        phoenix: &Client,
        verdict: Verdict,
        supported: Option<&str>,
    ) {
        let installed = phoenix.version.clone();
        let mut pick = None;
        let mut beside = None;
        if !self.discord.beside_read {
            self.discord.beside_read = true;
            self.discord
                .refresh_beside(&self.backend, phoenix.root.clone());
        }
        self.discord_builds_here(ui, phoenix);
        if verdict == Verdict::Newer
            && let (Some(s), Some(d)) = (supported, self.discord.distro().cloned())
        {
            ui.add_space(theme::S3);
            let label = self.tr.f("gui-dbuild-back", &[("version", s)]);
            if button_row(
                ui,
                vec![Button::new(&label, Kind::Ghost).icon(icon::ARROW_COUNTER_CLOCKWISE)],
            ) == Some(0)
            {
                pick = Some(d);
            }
        }
        let latest = self.discord.latest.clone();
        if latest.is_empty() {
            if let Some(d) = pick {
                self.discord.download_distro(&self.backend, d, true);
            }
            return;
        }
        ui.add_space(theme::S4);
        widgets::text(
            ui,
            self.tr.t("gui-dbuild-latest-title"),
            theme::semibold(theme::T_CAPTION),
            color::TEXT,
        );
        widgets::caption(ui, self.tr.t("gui-dbuild-latest-hint"));
        ui.add_space(theme::S2);
        for (release, found) in &latest {
            let channel = self
                .tr
                .t(&format!("gui-dbuild-channel-{}", release.api_name()));
            ui.horizontal(|ui| match found {
                Ok(d) => {
                    let is_installed = installed.as_deref().is_some_and(|i| {
                        phoecord_installer::discord_build::same_build(i, &d.version)
                    });
                    widgets::body(
                        ui,
                        self.tr.f(
                            "gui-dbuild-latest-row",
                            &[
                                ("channel", &channel),
                                ("version", &d.version),
                                ("mb", &format!("{:.0}", d.size as f64 / MB)),
                            ],
                        ),
                    );
                    let (key, tone) = if crate::discord_build::has_table(&d.version) {
                        ("gui-dbuild-latest-supported", Tone::Ok)
                    } else {
                        ("gui-dbuild-latest-gate-only", Tone::Warn)
                    };
                    widgets::pill(
                        ui,
                        Id::new(("dbuild-latest", release.api_name())),
                        &self.tr.t(key),
                        tone,
                    );
                    if is_installed {
                        widgets::caption(ui, self.tr.t("gui-dbuild-latest-installed"));
                    } else {
                        let label = self.tr.t("gui-dbuild-latest-install");
                        let kept = self.discord.beside.iter().any(|(v, _)| {
                            phoecord_installer::discord_build::same_build(v, &d.version)
                        });
                        if kept {
                            widgets::caption(ui, self.tr.t("gui-dbuild-latest-kept"));
                        } else if Button::new(&label, Kind::Ghost)
                            .icon(icon::DOWNLOAD_SIMPLE)
                            .show(ui)
                            .clicked()
                        {
                            beside = Some(d.clone());
                        }
                    }
                }
                Err(why) => {
                    widgets::caption(
                        ui,
                        self.tr.f(
                            "gui-dbuild-latest-failed",
                            &[("channel", &channel), ("why", why)],
                        ),
                    );
                }
            });
        }
        if let Some(d) = pick {
            self.discord.download_distro(&self.backend, d, true);
        }
        if let Some(d) = beside {
            self.discord
                .download_beside(&self.backend, d, phoenix.root.clone());
        }
    }

    /// The Phoenix builds on this PC (2.4.30): the installed one and those kept beside it, each
    /// started from here, one of them the default of "Open Discord" and `phoecord launch`
    /// (`[phoenix] build`), the kept ones removable.
    fn discord_builds_here(&mut self, ui: &mut egui::Ui, phoenix: &Client) {
        if self.discord.beside.is_empty() {
            return;
        }
        ui.add_space(theme::S4);
        widgets::text(
            ui,
            self.tr.t("gui-dbuild-here-title"),
            theme::semibold(theme::T_CAPTION),
            color::TEXT,
        );
        widgets::caption(ui, self.tr.t("gui-dbuild-here-hint"));
        ui.add_space(theme::S2);
        let default = self.config.phoenix.build.clone();
        let unknown = self.tr.t("gui-dbuild-unknown-version");
        let mut rows = vec![(
            None,
            self.tr.f(
                "gui-dbuild-here-installed",
                &[("version", phoenix.version.as_deref().unwrap_or(&unknown))],
            ),
            phoenix.version.clone().unwrap_or_default(),
        )];
        for (v, _) in &self.discord.beside {
            rows.push((
                Some(v.clone()),
                self.tr.f("gui-dbuild-here-beside", &[("version", v)]),
                v.clone(),
            ));
        }
        let mut start = None;
        let mut make_default = None;
        let mut remove = None;
        for (build, label, version) in rows {
            let is_default = match (&build, &default) {
                (None, None) => true,
                (Some(b), Some(d)) => phoecord_installer::discord_build::same_build(b, d),
                _ => false,
            };
            ui.horizontal(|ui| {
                widgets::body(ui, label);
                let (key, tone) = if crate::discord_build::has_table(&version) {
                    ("gui-dbuild-latest-supported", Tone::Ok)
                } else {
                    ("gui-dbuild-latest-gate-only", Tone::Warn)
                };
                widgets::pill(
                    ui,
                    Id::new(("dbuild-here", version.as_str())),
                    &self.tr.t(key),
                    tone,
                );
                let t = self.tr.t("gui-dbuild-here-start");
                if Button::new(&t, Kind::Ghost)
                    .icon(icon::PLAY)
                    .show(ui)
                    .clicked()
                {
                    start = Some(build.clone().unwrap_or_else(|| "installed".into()));
                }
                if is_default {
                    widgets::caption(ui, self.tr.t("gui-dbuild-here-default"));
                } else {
                    let t = self.tr.t("gui-dbuild-here-make-default");
                    if Button::new(&t, Kind::Ghost).show(ui).clicked() {
                        make_default = Some(build.clone());
                    }
                }
                if let Some(b) = &build {
                    let t = self.tr.t("gui-dbuild-here-remove");
                    if Button::new(&t, Kind::Ghost)
                        .icon(icon::TRASH)
                        .show(ui)
                        .clicked()
                    {
                        remove = Some(b.clone());
                    }
                }
            });
        }
        if let Some(e) = &self.discord.beside_error {
            widgets::text(
                ui,
                self.tr.f("gui-dbuild-here-error", &[("why", e)]),
                theme::regular(theme::T_CAPTION),
                color::DANGER,
            );
        }
        if let Some(build) = start {
            self.backend
                .launch_build(phoecord_installer::Channel::Phoenix, Some(build));
        }
        if let Some(build) = make_default
            && let Err(e) = self.save_config(|c| c.phoenix.build = build.clone())
        {
            let t = self.tr.f("gui-pkg-err-io", &[("why", &e)]);
            self.toast(ui.ctx(), t, Tone::Danger);
        }
        if let Some(version) = remove {
            if self
                .config
                .phoenix
                .build
                .as_deref()
                .is_some_and(|d| phoecord_installer::discord_build::same_build(d, &version))
            {
                let _ = self.save_config(|c| c.phoenix.build = None);
            }
            self.discord
                .remove_beside(&self.backend, phoenix.root.clone(), version);
        }
    }

    fn discord_build_body(
        &mut self,
        ui: &mut egui::Ui,
        phoenix: &Client,
        verdict: Verdict,
        step: &Step,
        supported: Option<&str>,
    ) {
        let ctx = ui.ctx().clone();
        let size = self.discord.distro().map(|d| d.size);
        let line = |ui: &mut egui::Ui, s: String| {
            ui.scope(|ui| {
                ui.set_max_width(620.0f32.min(ui.available_width()));
                widgets::caption(ui, s);
            });
        };
        match step {
            Step::Unchecked | Step::Checking => {
                indeterminate(ui, &ctx);
            }
            Step::Downloading {
                done,
                total,
                started,
            } => {
                let frac = if *total == 0 {
                    0.0
                } else {
                    *done as f32 / *total as f32
                };
                let shown = motion::tween(
                    &ctx,
                    Id::new("dbuild-bar"),
                    frac,
                    dur::SMALL,
                    motion::out_cubic,
                );
                let pct = format!("{:.0}", frac * 100.0);
                bar(
                    ui,
                    shown,
                    &self.tr.f("gui-dbuild-progress-a11y", &[("pct", &pct)]),
                );
                ui.add_space(theme::S2);
                let now = ctx.input(|i| i.time);
                let speed = started.and_then(|(t0, b0)| {
                    let secs = now - t0;
                    (secs > 0.5 && *done > b0).then(|| (*done - b0) as f64 / MB / secs)
                });
                let text = match speed {
                    Some(s) => self.tr.f(
                        "gui-dbuild-progress",
                        &[
                            ("done", &mb(*done)),
                            ("total", &mb(*total)),
                            ("speed", &format!("{s:.1}")),
                        ],
                    ),
                    None => self.tr.f(
                        "gui-dbuild-progress-start",
                        &[("done", &mb(*done)), ("total", &mb(*total))],
                    ),
                };
                // The numbers change every chunk: monospace digits keep the line from jittering.
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        widgets::text(
                            ui,
                            text,
                            egui::FontId::monospace(theme::T_CAPTION),
                            color::MUTED,
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let cancel = self.tr.t("gui-dbuild-cancel");
                            if Button::new(&cancel, Kind::Ghost)
                                .icon(icon::X)
                                .show(ui)
                                .clicked()
                            {
                                self.discord.cancel();
                            }
                        });
                    },
                );
            }
            Step::Unpacking => {
                indeterminate(ui, &ctx);
                ui.add_space(theme::S2);
                line(ui, self.tr.t("gui-dbuild-unpacking"));
            }
            Step::Installing => {
                indeterminate(ui, &ctx);
                ui.add_space(theme::S2);
                line(ui, self.tr.t("gui-dbuild-installing"));
            }
            Step::Staged { version, running } => {
                if *running {
                    widgets::text(
                        ui,
                        self.tr.t("gui-dbuild-running"),
                        theme::regular(theme::T_CAPTION),
                        color::WARN,
                    );
                } else {
                    line(ui, self.tr.f("gui-dbuild-staged", &[("version", version)]));
                }
                ui.add_space(theme::S3);
                let install = self.tr.t("gui-dbuild-install");
                if button_row(
                    ui,
                    vec![Button::new(&install, Kind::Secondary).icon(icon::ARROW_CIRCLE_UP)],
                ) == Some(0)
                {
                    self.discord.install(&self.backend, phoenix.root.clone());
                }
            }
            Step::Idle | Step::Failed(_) | Step::InstallFailed(_) => {
                match verdict {
                    Verdict::Supported => line(ui, self.tr.t("gui-dbuild-ok")),
                    Verdict::Partial => line(ui, self.tr.t("gui-dbuild-partial")),
                    Verdict::Newer => line(ui, self.tr.t("gui-dbuild-newer")),
                    Verdict::Unknown if phoenix.version.is_none() => {
                        line(ui, self.tr.t("gui-dbuild-unreadable"))
                    }
                    Verdict::Unknown => line(ui, self.tr.t("gui-dbuild-no-list")),
                    Verdict::Older => {
                        let s = supported.unwrap_or_default();
                        match size {
                            Some(size) => line(
                                ui,
                                self.tr.f(
                                    "gui-dbuild-older",
                                    &[
                                        ("supported", s),
                                        ("mb", &format!("{:.0}", size as f64 / MB)),
                                    ],
                                ),
                            ),
                            None => line(ui, self.tr.t("gui-dbuild-no-package")),
                        }
                    }
                }
                let error = match step {
                    Step::Failed(f) => Some(self.dbuild_fail(f, size.unwrap_or(0))),
                    Step::InstallFailed(why) => {
                        Some(self.tr.f("gui-dbuild-err-install", &[("why", why)]))
                    }
                    _ => None,
                };
                if let Some(e) = &error {
                    ui.add_space(theme::S2);
                    ui.horizontal_top(|ui| {
                        widgets::text(ui, icon::WARNING_CIRCLE, theme::icon(15.0), color::DANGER);
                        ui.vertical(|ui| {
                            ui.set_max_width(600.0f32.min(ui.available_width()));
                            widgets::text(
                                ui,
                                e.as_str(),
                                theme::regular(theme::T_CAPTION),
                                color::DANGER,
                            );
                        });
                    });
                }
                let offer = verdict == Verdict::Older && size.is_some();
                if offer {
                    ui.add_space(theme::S3);
                    let label = if self.discord.partial > 0 {
                        self.tr.f(
                            "gui-dbuild-resume",
                            &[
                                ("done", &mb(self.discord.partial)),
                                ("total", &mb(size.unwrap_or(0))),
                            ],
                        )
                    } else {
                        self.tr.f(
                            "gui-dbuild-download",
                            &[("version", supported.unwrap_or_default())],
                        )
                    };
                    let again = self.tr.t("gui-dbuild-retry");
                    let mut b =
                        vec![Button::new(&label, Kind::Secondary).icon(icon::DOWNLOAD_SIMPLE)];
                    if matches!(step, Step::InstallFailed(_)) {
                        b.push(Button::new(&again, Kind::Ghost).icon(icon::ARROWS_CLOCKWISE));
                    }
                    match button_row(ui, b) {
                        Some(0) => self.discord.download(&self.backend),
                        Some(1) => self.discord.check(&self.backend, true),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Plain words for a failed download, with what to do next.
    fn dbuild_fail(&self, f: &Fail, size: u64) -> String {
        match f {
            Fail::Network => self.tr.t("gui-dbuild-err-network"),
            Fail::Hash => self.tr.t("gui-dbuild-err-hash"),
            // The package, then its unpacked files (about three times its size).
            Fail::DiskFull => self.tr.f(
                "gui-dbuild-err-disk",
                &[("mb", &format!("{:.0}", (size * 4) as f64 / MB))],
            ),
            Fail::Server => self.tr.t("gui-dbuild-err-server"),
            Fail::Refused => self.tr.t("gui-dbuild-err-refused"),
            Fail::Other(why) => self.tr.f("gui-dbuild-err-other", &[("why", why)]),
            Fail::Cancelled => String::new(),
        }
    }
}

/// A thin determinate bar, labelled for screen readers.
fn bar(ui: &mut egui::Ui, frac: f32, label: &str) {
    let (r, resp) =
        ui.allocate_exact_size(vec2(ui.available_width().min(520.0), 4.0), Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, label)
    });
    ui.painter().rect_filled(r, theme::radius(2), color::RAISED);
    let fill = Rect::from_min_size(r.min, vec2(r.width() * frac.clamp(0.0, 1.0), r.height()));
    ui.painter()
        .rect_filled(fill, theme::radius(2), color::ROSE);
}

/// The running bar of a step whose length is unknown (the install tab's phase rows use the same).
fn indeterminate(ui: &mut egui::Ui, ctx: &egui::Context) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(520.0), 4.0), Sense::hover());
    ui.painter().rect_filled(r, theme::radius(2), color::RAISED);
    let t = if motion::reduced(ctx) {
        0.3
    } else {
        (ctx.input(|i| i.time) as f32 * 0.9).fract()
    };
    let x0 = r.left() + (r.width() + 90.0) * motion::in_out_cubic(t) - 90.0;
    let seg = Rect::from_x_y_ranges(x0.max(r.left())..=(x0 + 90.0).min(r.right()), r.y_range());
    if seg.width() > 0.0 {
        ui.painter().rect_filled(seg, theme::radius(2), color::ROSE);
    }
    if !motion::reduced(ctx) {
        ctx.request_repaint();
    }
}
