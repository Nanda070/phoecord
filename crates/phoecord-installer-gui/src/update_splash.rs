//! The "Updating PhoeCord to x.y.z" splash (owner, 2026-12-13): a small borderless window that
//! `phoecord launch` opens while the setup of a downloaded update runs, so the user can see that
//! PhoeCord is updating instead of waiting for a Discord that starts late. Started as
//! `phoecord-installer --update-splash <version> --data <folder> --lang <code>` (from a copy of
//! this exe: the setup replaces the real one); the protocol that ends it is
//! `phoecord_installer::update_splash`.
//!
//! The look is the logo's: the flame in its orange gradient on the window's near-black, a soft
//! orange light behind it, the line under it and a bar that slides in the same gradient. It
//! fades in over [`FADE`] and out the same way, rounded, centred on the primary screen, no
//! taskbar button. No web view, no network.

use crate::motion::{in_out_cubic, out_cubic};
use crate::text::Tr;
use crate::theme::{self, color};
use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, Stroke, TextureHandle, TextureOptions,
    epaint::Mesh, pos2, vec2,
};
use phoecord_installer::update_splash::{self as proto, Next};
use std::path::PathBuf;
use std::time::Instant;

/// The window, points.
const SIZE: [f32; 2] = [400.0, 236.0];
/// Fade in and out, seconds.
const FADE: f32 = 0.3;
/// How long the "did not install" line stays, seconds.
const FAILED_HOLD: f32 = 2.5;
/// How often the end file is looked at, seconds.
const POLL: f32 = 0.25;
/// One sweep of the bar, seconds.
const SWEEP: f32 = 1.5;

/// The logo's flame: bottom, middle and top of its gradient (`assets/logo.svg`).
const FLAME_LOW: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x1A);
const FLAME_MID: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x1F);
const FLAME_TOP: Color32 = Color32::from_rgb(0xFF, 0xD2, 0x4A);

/// `Some` when `args` ask for the splash: runs it and gives its result.
pub fn maybe_run(args: &[String]) -> Option<eframe::Result<()>> {
    let at = args.iter().position(|a| a == proto::FLAG)?;
    let version = args.get(at + 1)?.clone();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let data = PathBuf::from(value("--data")?);
    let lang = value("--lang");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PhoeCord")
            .with_app_id("dev.phoecord.update-splash")
            .with_inner_size(SIZE)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_icon(theme::icon_data()),
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    Some(eframe::run_native(
        "PhoeCord update",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(Splash {
                version,
                data,
                tr: Tr::new(lang.as_deref()),
                flame: None,
                born: Instant::now(),
                last_poll: None,
                closing: None,
            }))
        }),
    ))
}

struct Splash {
    version: String,
    data: PathBuf,
    tr: Tr,
    flame: Option<TextureHandle>,
    born: Instant,
    last_poll: Option<Instant>,
    /// When the fade out starts and whether the line says it failed.
    closing: Option<(Instant, bool)>,
}

impl Splash {
    fn poll(&mut self) {
        if self.closing.is_some()
            || self
                .last_poll
                .is_some_and(|t| t.elapsed().as_secs_f32() < POLL)
        {
            return;
        }
        self.last_poll = Some(Instant::now());
        let end = proto::read_end(&self.data);
        match proto::next(end.as_ref(), self.born.elapsed().as_secs()) {
            Next::Wait => {}
            Next::Close => self.closing = Some((Instant::now(), false)),
            Next::Failed => self.closing = Some((Instant::now(), true)),
        }
    }

    /// Opacity of everything now, and whether the window should close.
    fn alpha(&self) -> (f32, bool) {
        let a_in = out_cubic((self.born.elapsed().as_secs_f32() / FADE).clamp(0.0, 1.0));
        match self.closing {
            None => (a_in, false),
            Some((at, failed)) => {
                let hold = if failed { FAILED_HOLD } else { 0.0 };
                let out = ((at.elapsed().as_secs_f32() - hold) / FADE).clamp(0.0, 1.0);
                (a_in * (1.0 - out), out >= 1.0)
            }
        }
    }
}

impl eframe::App for Splash {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll();
        let (a, done) = self.alpha();
        if done {
            proto::clear(&self.data);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        ctx.request_repaint();
        let tex = self
            .flame
            .get_or_insert_with(|| {
                ctx.load_texture("flame", flame_image(192), TextureOptions::LINEAR)
            })
            .clone();
        let failed = self.closing.is_some_and(|(_, f)| f);
        let line = if failed {
            self.tr.t("gui-splash-failed")
        } else {
            self.tr
                .f("gui-splash-updating", &[("version", &self.version)])
        };
        let t = self.born.elapsed().as_secs_f32();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                paint(ui.painter(), ui.max_rect(), &tex, &line, t, a, failed);
            });
    }
}

fn paint(
    p: &egui::Painter,
    area: Rect,
    flame: &TextureHandle,
    line: &str,
    t: f32,
    a: f32,
    failed: bool,
) {
    let card = area.shrink(2.0);
    p.rect_filled(card, 20.0, theme::fade(color::BG, a));
    p.rect_stroke(
        card,
        20.0,
        Stroke::new(1.0_f32, theme::fade(color::LINE_STRONG, a)),
        egui::StrokeKind::Inside,
    );
    let cx = card.center().x;
    // The light behind the flame breathes slowly.
    let breath = 0.5 + 0.5 * (t * 2.2).sin();
    let flame_c = pos2(cx, card.top() + 84.0);
    crate::backdrop::glow(
        p,
        flame_c,
        vec2(150.0, 110.0),
        theme::fade(FLAME_LOW, (0.16 + 0.05 * breath) * a),
    );
    // The flame rises into place in the first moments, then rests.
    let rise = 14.0 * (1.0 - out_cubic((t / 0.6).clamp(0.0, 1.0)));
    let size = 76.0 * (1.0 + 0.015 * breath);
    p.image(
        flame.id(),
        Rect::from_center_size(flame_c + vec2(0.0, rise), vec2(size, size)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE.gamma_multiply(a),
    );
    let text_col = if failed { color::WARN } else { color::TEXT };
    p.text(
        pos2(cx, card.top() + 152.0),
        Align2::CENTER_CENTER,
        line,
        FontId::proportional(theme::T_TITLE),
        theme::fade(text_col, a),
    );
    bar(
        p,
        Rect::from_center_size(pos2(cx, card.top() + 188.0), vec2(220.0, 4.0)),
        t,
        a,
        failed,
    );
}

/// The track and the gradient piece sliding over it: it eases out of the left edge, across, and
/// off the right edge, then again.
fn bar(p: &egui::Painter, track: Rect, t: f32, a: f32, failed: bool) {
    p.rect_filled(track, 2.0, theme::fade(color::LINE, a));
    if failed {
        return;
    }
    let (from, to) = piece(t, track.width());
    let (x0, x1) = (
        track.left() + from.max(0.0),
        track.left() + to.min(track.width()),
    );
    if x1 <= x0 {
        return;
    }
    let width = to - from;
    let colour_at = |x: f32| {
        let k = ((x - track.left() - from) / width).clamp(0.0, 1.0);
        if k < 0.6 {
            theme::lerp_color(FLAME_LOW, FLAME_MID, k / 0.6)
        } else {
            theme::lerp_color(FLAME_MID, FLAME_TOP, (k - 0.6) / 0.4)
        }
    };
    let mut m = Mesh::default();
    let steps = 24;
    for i in 0..=steps {
        let x = x0 + (x1 - x0) * i as f32 / steps as f32;
        let c = theme::fade(colour_at(x), a);
        m.colored_vertex(Pos2::new(x, track.top()), c);
        m.colored_vertex(Pos2::new(x, track.bottom()), c);
    }
    for i in 0..steps {
        let k = 2 * i;
        m.add_triangle(k, k + 1, k + 2);
        m.add_triangle(k + 1, k + 3, k + 2);
    }
    p.add(m);
}

/// Where the sliding piece of a track `w` wide is at `t` seconds: `(left, right)` relative to the
/// track's left edge, and either may be outside `0..w` while it enters or leaves.
fn piece(t: f32, w: f32) -> (f32, f32) {
    let len = w * 0.42;
    let k = in_out_cubic((t % SWEEP) / SWEEP);
    let left = -len + (w + len) * k;
    (left, left + len)
}

/// The logo's flame (`assets/logo.svg`, 72 x 72 units) rasterised to `px` x `px`: its gradient,
/// the inner drop cut out, transparent around it, anti-aliased by 4 x 4 samples per pixel.
fn flame_image(px: usize) -> ColorImage {
    let outer = flatten(&OUTER);
    let inner = flatten(&INNER);
    let mut pixels = vec![Color32::TRANSPARENT; px * px];
    const AA: usize = 4;
    for y in 0..px {
        for x in 0..px {
            let mut hit = 0;
            let mut ysum = 0.0;
            for sy in 0..AA {
                for sx in 0..AA {
                    let u = (x as f32 + (sx as f32 + 0.5) / AA as f32) / px as f32 * 72.0;
                    let v = (y as f32 + (sy as f32 + 0.5) / AA as f32) / px as f32 * 72.0;
                    if inside(&outer, u, v) && !inside(&inner, u, v) {
                        hit += 1;
                        ysum += v;
                    }
                }
            }
            if hit > 0 {
                let c = gradient(ysum / hit as f32);
                let alpha = (hit as f32 / (AA * AA) as f32 * 255.0).round() as u8;
                pixels[y * px + x] = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
            }
        }
    }
    ColorImage::new([px, px], pixels)
}

/// The logo's `linearGradient`: bottom of the flame (y 54) to its top (y 10).
fn gradient(y: f32) -> Color32 {
    let k = ((54.0 - y) / 44.0).clamp(0.0, 1.0);
    if k < 0.6 {
        theme::lerp_color(FLAME_LOW, FLAME_MID, k / 0.6)
    } else {
        theme::lerp_color(FLAME_MID, FLAME_TOP, (k - 0.6) / 0.4)
    }
}

type P = (f32, f32);
/// Start point and cubic segments (two control points, end point) of the logo's two paths, the
/// `d` attributes of `assets/logo.svg` with their relative commands made absolute.
const OUTER: (P, [[P; 3]; 6]) = (
    (36.0, 10.0),
    [
        [(40.0, 19.0), (50.0, 24.0), (50.0, 38.0)],
        [(50.0, 47.0), (44.0, 54.0), (36.0, 54.0)],
        [(28.0, 54.0), (22.0, 47.0), (22.0, 38.0)],
        [(22.0, 31.0), (25.0, 27.0), (28.0, 24.0)],
        [(28.0, 29.0), (30.0, 32.0), (33.0, 33.0)],
        [(31.0, 25.0), (34.0, 16.0), (36.0, 10.0)],
    ],
);
const INNER: (P, [[P; 3]; 4]) = (
    (36.0, 34.0),
    [
        [(39.0, 38.0), (42.0, 40.0), (42.0, 45.0)],
        [(42.0, 49.0), (39.0, 52.0), (36.0, 52.0)],
        [(33.0, 52.0), (30.0, 49.0), (30.0, 45.0)],
        [(30.0, 41.0), (33.0, 39.0), (36.0, 34.0)],
    ],
);

/// The path as a polygon: each cubic cut into 16 straight pieces.
fn flatten<const N: usize>(path: &(P, [[P; 3]; N])) -> Vec<P> {
    let mut pts = vec![path.0];
    let mut from = path.0;
    for [c1, c2, to] in path.1 {
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            let m = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| {
                m * m * m * a + 3.0 * m * m * t * b + 3.0 * m * t * t * c + t * t * t * d
            };
            pts.push((f(from.0, c1.0, c2.0, to.0), f(from.1, c1.1, c2.1, to.1)));
        }
        from = to;
    }
    pts
}

/// Even-odd point in polygon.
fn inside(poly: &[P], x: f32, y: f32) -> bool {
    let mut in_ = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            in_ = !in_;
        }
        j = i;
    }
    in_
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flame_is_orange_opaque_inside_and_clear_outside() {
        let img = flame_image(72);
        let at = |x: usize, y: usize| img.pixels[y * 72 + x];
        assert_eq!(at(0, 0).a(), 0, "corner");
        assert_eq!(at(25, 44).a(), 255, "body of the flame");
        assert_eq!(at(36, 42).a(), 0, "the cut-out drop in the middle");
        let low = at(29, 50);
        let high = at(34, 20);
        assert!(
            low.r() == 255 && low.g() < high.g(),
            "darker orange at the bottom"
        );
    }

    #[test]
    fn the_bar_piece_enters_crosses_and_leaves() {
        let (l0, r0) = piece(0.0, 200.0);
        assert!(r0 <= 0.0 && l0 < 0.0, "starts off the left edge");
        let (l, r) = piece(SWEEP * 0.5, 200.0);
        assert!(l > 0.0 && r < 200.0, "in the middle at half time: {l} {r}");
        let (l1, _) = piece(SWEEP * 0.999, 200.0);
        assert!(l1 > 190.0, "off the right edge at the end of a sweep");
    }

    #[test]
    fn the_flag_needs_a_version_and_a_data_folder() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Missing `--data`: not the splash (and not run here, which would open a window).
        assert!(a(&[proto::FLAG, "1.0.3"]).iter().all(|x| x != "--data"));
        assert!(
            maybe_run(&a(&["phoecord-installer"])).is_none(),
            "no flag: the normal window"
        );
        assert!(maybe_run(&a(&[proto::FLAG, "1.0.3"])).is_none());
    }
}
