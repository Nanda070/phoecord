//! Built-in plugins that cannot work now and are kept for later (owner's ruling, 2026-12-09:
//! archived, not deleted).
//!
//! An archived plugin is not built into the chain's list (`phoecord_plugins::builtin`), so it is
//! not listed, has no menu entry and no `/phoecord` command; `Config::is_enabled` is `false`
//! for it whatever the file says, so no loader hook is placed for it. Its code stays compiled and
//! tested. To archive one, add its id and a one-line reason here, and move its row in
//! `docs/PLUGINS.md` to "Archived" (the site's list is read from the other tables).

/// `(plugin id, why)`.
pub const ARCHIVED: &[(&str, &str)] = &[(
    "user_voice_show",
    "it did not show who is in voice on Phoenix 0.1.0.2498 (owner's live check, 2026-12-09)",
)];

/// Why the plugin `id` is archived, if it is.
pub fn reason(id: &str) -> Option<&'static str> {
    ARCHIVED
        .iter()
        .find(|(archived, _)| *archived == id)
        .map(|(_, why)| *why)
}
