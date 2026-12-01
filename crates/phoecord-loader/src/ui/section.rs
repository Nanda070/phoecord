//! What the four pages of PhoeCord's settings section show, and what a click on them does (task
//! 2.3.24), as plain data. The models are [`super::phoecord_page`], [`super::plugins_page`],
//! [`super::themes_page`] and [`super::backup`]; this module lays each out as a tree of [`Node`]s
//! after Vencord's pages, which `hooks::section_draw` turns into the client's elements, and keeps
//! what a page remembers between draws ([`State`]). A click is a [`Press`]; [`State::press`]
//! either changes the state or gives the [`Effect`] the host runs.
//!
//! **No text field yet.** Phoenix's text input cannot be made from the loader, so a
//! [`Node::Field`] (the plugin search, the upstream proxy, text, number and list settings) is
//! drawn as its value, and the search not at all. When there is an input, only the drawing
//! changes: what is typed goes to [`State::typed`].
//!
//! The Plugins page shows [`PER_PAGE`] cards at a time: it is not known whether the settings pane
//! scrolls a page of PhoeCord's (2.5.1).

use super::backup::{self, Plan};
use super::packages::Ui;
use super::phoecord_page::{self, QuickAction};
use super::plugins_page::{self, Card, Dialog, Filter};
use super::settings::{self, Source, Stored};
use super::themes_page;
use crate::theme::Hsla;
use phoecord_core::{SettingKind, Val};
use phoecord_transport::config::Config;

/// How many plugin cards one page of the list holds.
pub const PER_PAGE: usize = 12;
/// The most lines of changes, or of skipped things, a restore's report writes.
const REPORT_LINES: usize = 30;
/// What a stored key or token is shown as.
const MASK: &str = "••••••";

/// The keys of the strings only the drawing uses, so a test can check both languages have them.
pub const KEYS: &[&str] = &[
    "phoenix-section-ok",
    "phoenix-section-previous",
    "phoenix-section-next",
    "phoenix-section-page",
    "phoenix-section-read-only",
    "phoenix-section-empty",
    "phoenix-section-loading",
    "phoenix-section-more",
    "phoenix-section-restart-title",
    "phoenix-section-restart-body",
    "phoenix-section-removed",
    "phoenix-section-theme-imported",
    "phoenix-section-theme-skipped",
    "phoenix-section-themes-added",
    "phoenix-section-themes-complete",
    "phoenix-backup-contents",
    "phoenix-backup-contents-plugins",
    "phoenix-backup-contents-theme",
    "phoenix-backup-contents-own",
    "phoenix-backup-contents-never",
];

/// One of the section's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionPage {
    PhoeCord,
    Plugins,
    Themes,
    Backup,
}

/// How a button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Plain,
    Danger,
    /// The picked one of a group (a filter, a choice).
    Selected,
}

/// How a card looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardTone {
    Plain,
    Warning,
    /// The theme in use.
    Active,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub tone: ButtonTone,
    pub press: Press,
}

/// Which text a [`Node::Field`] holds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FieldId {
    Search,
    Upstream,
    /// A text, number or list setting; a list is one item per line.
    Setting {
        plugin: String,
        key: String,
    },
}

/// One thing on a page, in drawing order.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// The page's title.
    Title(String),
    /// The title of a part of the page.
    Heading(String),
    Text(String),
    /// Secondary text.
    Muted(String),
    /// Text that warns.
    Alert(String),
    /// A theme's colours, as squares.
    Swatches(Vec<Hsla>),
    /// The client's own switch row.
    Switch {
        label: String,
        on: bool,
        press: Press,
    },
    /// Buttons side by side, wrapping.
    Buttons(Vec<Button>),
    /// A note for a page whose text fields cannot be typed in (the client's field was not
    /// located): drawn as muted text then, and not at all beside a field.
    NoInput(String),
    /// Where a text field goes; `shown` is what it holds now, which a new field does not show.
    Field {
        id: FieldId,
        /// What the field would hold.
        value: String,
        /// The value as text for now; empty draws nothing.
        shown: String,
    },
    Card {
        tone: CardTone,
        /// A click anywhere on the card.
        press: Option<Press>,
        children: Vec<Node>,
    },
    /// Up to two cards side by side; one alone takes half the width.
    Columns(Vec<Node>),
}

/// What the user clicked. A switch also says the state it now shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Press {
    Quick(QuickAction),
    AskRestart,
    Language(Option<String>),
    FullReady,
    Filter(Filter),
    /// The page of the plugin list, from 0.
    Show(usize),
    /// A plugin's cog.
    Cog(String),
    Enable(String),
    Flag {
        plugin: String,
        key: String,
    },
    Choose {
        plugin: String,
        key: String,
        index: usize,
    },
    Reset {
        plugin: String,
        key: String,
    },
    Install,
    AskRemove {
        id: String,
        name: String,
    },
    Theme(String),
    ThemeAction(themes_page::Action),
    Export,
    Import,
    /// Of the confirm step on the page.
    Yes,
    No,
    /// Closes the notice.
    Dismiss,
}

/// What the host has to do for a click.
#[derive(Clone, Debug)]
pub enum Effect {
    Quick(QuickAction),
    Own(phoecord_page::Edit),
    Plugin(settings::Edit),
    /// An option picked: the host knows the options ([`choose`]).
    Choose {
        plugin: String,
        key: String,
        index: usize,
    },
    /// Text typed into a setting: the host knows its kind ([`typed_setting`]).
    Typed {
        plugin: String,
        key: String,
        text: String,
    },
    Install,
    Remove {
        id: String,
        name: String,
    },
    SelectTheme(String),
    ThemeAction(themes_page::Action),
    Export,
    PickBackup,
    Restore(Box<Plan>),
}

/// A confirm step waiting for the user.
#[derive(Clone, Debug)]
pub enum Pending {
    Restart,
    Remove { id: String, name: String },
    Restore(Box<Plan>),
}

/// How something went, shown at the top of the page until closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub failed: bool,
    pub lines: Vec<String>,
}

/// What the pages remember between draws.
#[derive(Default)]
pub struct State {
    page: Option<SectionPage>,
    pub view: plugins_page::View,
    /// The page of the plugin list.
    pub shown: usize,
    /// The plugin whose settings are open.
    pub open: Option<String>,
    pub pending: Option<Pending>,
    pub notice: Option<Notice>,
}

impl State {
    /// Called by each draw: another page than the last drops what was waiting on the other.
    pub fn enter(&mut self, page: SectionPage) {
        if self.page.replace(page).is_some_and(|last| last != page) {
            self.pending = None;
            self.notice = None;
            self.open = None;
        }
    }

    /// The page last drawn.
    pub fn page(&self) -> Option<SectionPage> {
        self.page
    }

    pub fn tell(&mut self, failed: bool, lines: Vec<String>) {
        self.notice = Some(Notice { failed, lines });
    }

    /// A click on `press`; `on` is what a switch shows after it.
    pub fn press(&mut self, press: &Press, on: bool) -> Option<Effect> {
        let setting = |plugin: &String, key: &String, value| {
            Effect::Plugin(settings::Edit::Set {
                plugin: plugin.clone(),
                key: key.clone(),
                value,
            })
        };
        // A click on anything else leaves the confirm step and the last notice behind.
        if !matches!(press, Press::Yes) {
            self.pending = None;
        }
        self.notice = None;
        Some(match press {
            Press::Quick(action) => Effect::Quick(*action),
            Press::AskRestart => {
                self.pending = Some(Pending::Restart);
                return None;
            }
            Press::Language(language) => {
                Effect::Own(phoecord_page::Edit::Language(language.clone()))
            }
            Press::FullReady => Effect::Own(phoecord_page::Edit::FullReady(on)),
            Press::Filter(filter) => {
                self.view.filter = *filter;
                self.shown = 0;
                self.open = None;
                return None;
            }
            Press::Show(page) => {
                self.shown = *page;
                self.open = None;
                return None;
            }
            Press::Cog(id) => {
                self.open = (self.open.as_ref() != Some(id)).then(|| id.clone());
                return None;
            }
            Press::Enable(plugin) => Effect::Plugin(settings::Edit::Enable {
                plugin: plugin.clone(),
                on,
            }),
            Press::Flag { plugin, key } => setting(plugin, key, Val::Bool(on)),
            Press::Choose { plugin, key, index } => Effect::Choose {
                plugin: plugin.clone(),
                key: key.clone(),
                index: *index,
            },
            Press::Reset { plugin, key } => Effect::Plugin(settings::Edit::Reset {
                plugin: plugin.clone(),
                key: key.clone(),
            }),
            Press::Install => Effect::Install,
            Press::AskRemove { id, name } => {
                self.pending = Some(Pending::Remove {
                    id: id.clone(),
                    name: name.clone(),
                });
                return None;
            }
            Press::Theme(id) => Effect::SelectTheme(id.clone()),
            Press::ThemeAction(action) => Effect::ThemeAction(*action),
            Press::Export => Effect::Export,
            Press::Import => Effect::PickBackup,
            Press::Yes => match self.pending.take()? {
                Pending::Restart => Effect::Quick(QuickAction::RestartDiscord),
                Pending::Remove { id, name } => Effect::Remove { id, name },
                Pending::Restore(plan) => Effect::Restore(plan),
            },
            Press::No | Press::Dismiss => return None,
        })
    }

    /// Text typed into the field `id`: where a text input, once there is one, reports.
    pub fn typed(&mut self, id: &FieldId, text: &str) -> Option<Effect> {
        Some(match id {
            FieldId::Search => {
                self.view.query = text.to_string();
                self.shown = 0;
                self.open = None;
                return None;
            }
            FieldId::Upstream => Effect::Own(phoecord_page::Edit::Upstream(text.to_string())),
            FieldId::Setting { plugin, key } => Effect::Typed {
                plugin: plugin.clone(),
                key: key.clone(),
                text: text.to_string(),
            },
        })
    }
}

fn draft(src: &Source<'_>, plugin: &str, key: &str) -> Option<plugins_page::Draft> {
    plugins_page::dialog(src, plugin)?
        .fields
        .into_iter()
        .find(|f| f.control.key == key)
        .map(|f| f.draft)
}

/// The edit that picking option `index` stands for; `None` when nothing changes or the setting
/// is gone.
pub fn choose(
    src: &Source<'_>,
    plugin: &str,
    key: &str,
    index: usize,
) -> Result<Option<settings::Edit>, settings::EditError> {
    let mut draft = draft(src, plugin, key).ok_or(settings::EditError::Unknown)?;
    let plugins_page::Input::Choice { selected, .. } = &mut draft.input else {
        return Err(settings::EditError::WrongKind);
    };
    *selected = Some(index);
    draft.edit()
}

/// The edit that `text` typed into a text, number or list setting stands for.
pub fn typed_setting(
    src: &Source<'_>,
    plugin: &str,
    key: &str,
    text: &str,
) -> Result<Option<settings::Edit>, settings::EditError> {
    use plugins_page::Input;
    let mut draft = draft(src, plugin, key).ok_or(settings::EditError::Unknown)?;
    match &mut draft.input {
        Input::Text(s) | Input::Number(s) => *s = text.to_string(),
        Input::List(items) => *items = text.lines().map(str::to_string).collect(),
        Input::Switch(_) | Input::Choice { .. } => return Err(settings::EditError::WrongKind),
    }
    draft.edit()
}

fn button(label: String, tone: ButtonTone, press: Press) -> Button {
    Button { label, tone, press }
}

fn card(children: Vec<Node>) -> Node {
    toned(CardTone::Plain, children)
}

fn toned(tone: CardTone, children: Vec<Node>) -> Node {
    Node::Card {
        tone,
        press: None,
        children,
    }
}

/// A confirm step: what is asked, then yes and no.
fn confirm_card(
    title: String,
    lines: Vec<String>,
    yes: String,
    no: String,
    tone: ButtonTone,
) -> Node {
    let mut children = vec![Node::Heading(title)];
    children.extend(lines.into_iter().map(Node::Text));
    children.push(Node::Buttons(vec![
        button(yes, tone, Press::Yes),
        button(no, ButtonTone::Plain, Press::No),
    ]));
    toned(CardTone::Warning, children)
}

/// Title, subtitle and the notice, which every page starts with.
fn top(state: &State, title: String, subtitle: String, ui: Ui<'_>) -> Vec<Node> {
    let mut out = vec![Node::Title(title), Node::Muted(subtitle)];
    if let Some(notice) = &state.notice {
        let (tone, line): (_, fn(String) -> Node) = if notice.failed {
            (CardTone::Warning, Node::Alert)
        } else {
            (CardTone::Plain, Node::Text)
        };
        let mut children: Vec<Node> = notice.lines.iter().cloned().map(line).collect();
        children.push(Node::Buttons(vec![button(
            ui("phoenix-section-ok", &[]),
            ButtonTone::Plain,
            Press::Dismiss,
        )]));
        out.push(toned(tone, children));
    }
    out
}

/// The PhoeCord page.
pub fn phoecord(state: &State, config: &Config, ui: Ui<'_>) -> Vec<Node> {
    let plain = |key: &str| ui(key, &[]);
    let page = phoecord_page::page(config, &plain);
    let mut out = top(state, page.title, page.subtitle, ui);

    let actions = page
        .actions
        .into_iter()
        .map(|(action, label)| match action {
            // Restarting ends the client at once, so it asks first.
            QuickAction::RestartDiscord => button(label, ButtonTone::Plain, Press::AskRestart),
            other => button(label, ButtonTone::Primary, Press::Quick(other)),
        })
        .collect();
    out.push(card(vec![
        Node::Heading(page.actions_title),
        Node::Buttons(actions),
    ]));
    if matches!(state.pending, Some(Pending::Restart)) {
        out.push(confirm_card(
            plain("phoenix-section-restart-title"),
            vec![plain("phoenix-section-restart-body")],
            plain("phoenix-pc-restart"),
            plain("gui-cancel"),
            ButtonTone::Danger,
        ));
    }

    out.push(Node::Heading(page.settings_title));
    for field in page.fields {
        let mut children = Vec::new();
        match field.input {
            phoecord_page::Input::Switch { on } => children.push(Node::Switch {
                label: field.label,
                on,
                press: Press::FullReady,
            }),
            phoecord_page::Input::Choice { options, selected } => {
                children.push(Node::Text(field.label));
                let buttons = options.into_iter().enumerate().map(|(i, (value, label))| {
                    let tone = if i == selected {
                        ButtonTone::Selected
                    } else {
                        ButtonTone::Plain
                    };
                    let language = (!value.is_empty()).then_some(value);
                    button(label, tone, Press::Language(language))
                });
                children.push(Node::Buttons(buttons.collect()));
            }
            phoecord_page::Input::Text { value } => {
                children.push(Node::Text(field.label));
                let shown = if value.is_empty() {
                    plain("phoenix-section-empty")
                } else {
                    value.clone()
                };
                // The one text setting of the page.
                children.push(Node::Field {
                    id: FieldId::Upstream,
                    value,
                    shown,
                });
                children.push(Node::NoInput(plain("phoenix-section-read-only")));
            }
        }
        children.extend(field.hint.map(Node::Muted));
        children.extend(field.restart_note.map(Node::Muted));
        children.extend(field.warning.map(Node::Alert));
        out.push(card(children));
    }
    out
}

/// The Plugins page. `loaded` is false while the proxy has not said which plugins there are.
pub fn plugins(state: &State, src: &Source<'_>, loaded: bool, ui: Ui<'_>) -> Vec<Node> {
    let plain = |key: &str| ui(key, &[]);
    let page = plugins_page::page(src, &state.view);
    let mut out = top(state, page.title, page.subtitle, ui);
    out.push(card(vec![Node::Buttons(vec![button(
        page.install_label,
        ButtonTone::Primary,
        Press::Install,
    )])]));
    // The search goes here, above the filter.
    out.push(Node::Field {
        id: FieldId::Search,
        value: state.view.query.clone(),
        shown: String::new(),
    });
    let filters = page.filters.into_iter().map(|(filter, label)| {
        let tone = if filter == state.view.filter {
            ButtonTone::Selected
        } else {
            ButtonTone::Plain
        };
        button(label, tone, Press::Filter(filter))
    });
    out.push(Node::Buttons(filters.collect()));
    if !loaded {
        out.push(Node::Muted(plain("phoenix-section-loading")));
        return out;
    }
    if let Some(empty) = page.empty {
        out.push(Node::Muted(empty));
        return out;
    }

    let pages = page.cards.len().div_ceil(PER_PAGE).max(1);
    let shown = state.shown.min(pages - 1);
    let mut pair = Vec::new();
    for c in page.cards.iter().skip(shown * PER_PAGE).take(PER_PAGE) {
        let dialog = (state.open.as_deref() == Some(c.id.as_str()))
            .then(|| plugins_page::dialog(src, &c.id))
            .flatten();
        let removing = matches!(&state.pending, Some(Pending::Remove { id, .. }) if *id == c.id);
        let node = plugin_card(c, &page.settings_label, &page.remove_label, src);
        if dialog.is_none() && !removing {
            pair.push(node);
            if pair.len() == 2 {
                out.push(Node::Columns(std::mem::take(&mut pair)));
            }
            continue;
        }
        // An open card takes the whole width, with what it opened under it.
        if !pair.is_empty() {
            out.push(Node::Columns(std::mem::take(&mut pair)));
        }
        out.push(node);
        if removing && let Some(confirm) = plugins_page::ask_remove(c, ui) {
            out.push(confirm_card(
                confirm.title,
                vec![confirm.body],
                confirm.yes,
                confirm.no,
                ButtonTone::Danger,
            ));
        }
        if let Some(dialog) = dialog {
            out.push(settings_card(dialog, ui));
        }
    }
    if !pair.is_empty() {
        out.push(Node::Columns(pair));
    }
    if pages > 1 {
        let mut buttons = Vec::new();
        if shown > 0 {
            let press = Press::Show(shown - 1);
            buttons.push(button(
                plain("phoenix-section-previous"),
                ButtonTone::Plain,
                press,
            ));
        }
        if shown + 1 < pages {
            let press = Press::Show(shown + 1);
            buttons.push(button(
                plain("phoenix-section-next"),
                ButtonTone::Plain,
                press,
            ));
        }
        out.push(Node::Muted(ui(
            "phoenix-section-page",
            &[
                ("page", &(shown + 1).to_string()),
                ("pages", &pages.to_string()),
            ],
        )));
        out.push(Node::Buttons(buttons));
    }
    out
}

fn plugin_card(c: &Card, settings_label: &str, remove_label: &str, src: &Source<'_>) -> Node {
    let mut children = vec![
        Node::Switch {
            label: c.name.clone(),
            on: c.enabled,
            press: Press::Enable(c.id.clone()),
        },
        Node::Text(c.description.clone()),
        Node::Muted(c.byline.clone()),
    ];
    children.extend(c.crashed.clone().map(Node::Alert));
    if !c.rights.is_empty() {
        children.push(Node::Muted(format!(
            "{} {}",
            (src.ui)("phoenix-settings-rights"),
            c.rights.join("; ")
        )));
    }
    let mut buttons = Vec::new();
    if c.has_settings {
        buttons.push(button(
            format!("⚙ {settings_label}"),
            ButtonTone::Plain,
            Press::Cog(c.id.clone()),
        ));
    }
    if c.package {
        buttons.push(button(
            remove_label.to_string(),
            ButtonTone::Danger,
            Press::AskRemove {
                id: c.id.clone(),
                name: c.name.clone(),
            },
        ));
    }
    if !buttons.is_empty() {
        children.push(Node::Buttons(buttons));
    }
    card(children)
}

/// What a card's cog opened.
fn settings_card(dialog: Dialog, ui: Ui<'_>) -> Node {
    let mut children = vec![Node::Heading(dialog.name)];
    let mut read_only = false;
    for field in dialog.fields {
        let control = field.control;
        let plugin = dialog.id.clone();
        let key = control.key.clone();
        match control.kind {
            SettingKind::Bool => children.push(Node::Switch {
                label: control.label,
                on: control.value == Val::Bool(true),
                press: Press::Flag {
                    plugin: plugin.clone(),
                    key: key.clone(),
                },
            }),
            SettingKind::Choice => {
                children.push(Node::Text(control.label));
                let buttons = control.options.iter().enumerate().map(|(index, option)| {
                    let tone = if option.0 == control.value {
                        ButtonTone::Selected
                    } else {
                        ButtonTone::Plain
                    };
                    let press = Press::Choose {
                        plugin: plugin.clone(),
                        key: key.clone(),
                        index,
                    };
                    button(option.1.clone(), tone, press)
                });
                children.push(Node::Buttons(buttons.collect()));
            }
            _ => {
                read_only = true;
                children.push(Node::Text(control.label));
                let shown = if control.text.is_empty() {
                    ui("phoenix-section-empty", &[])
                } else if field.secret {
                    MASK.to_string()
                } else {
                    control.text.replace('\n', ", ")
                };
                // A key or token is not even handed to the drawing.
                let value = if field.secret {
                    String::new()
                } else {
                    control.text
                };
                children.push(Node::Field {
                    id: FieldId::Setting {
                        plugin: plugin.clone(),
                        key: key.clone(),
                    },
                    value,
                    shown,
                });
            }
        }
        children.extend(field.warning.map(Node::Alert));
        if control.stored != Stored::Default {
            children.push(Node::Buttons(vec![button(
                ui("phoenix-settings-reset", &[]),
                ButtonTone::Plain,
                Press::Reset { plugin, key },
            )]));
        }
    }
    if read_only {
        children.push(Node::NoInput(ui("phoenix-section-read-only", &[])));
    }
    card(children)
}

/// The Themes page, from its model.
pub fn themes(state: &State, page: themes_page::Page, ui: Ui<'_>) -> Vec<Node> {
    let mut out = top(state, page.title, page.subtitle, ui);
    let actions = page.actions.into_iter().map(|(action, label)| {
        let tone = match action {
            themes_page::Action::ImportCss => ButtonTone::Primary,
            _ => ButtonTone::Plain,
        };
        button(label, tone, Press::ThemeAction(action))
    });
    out.push(Node::Buttons(actions.collect()));
    out.extend(page.restart_note.map(Node::Muted));
    out.extend(page.empty.map(Node::Muted));
    for entry in page.entries {
        let mut children = vec![Node::Heading(entry.name)];
        if entry.active {
            children.push(Node::Text(page.active_label.clone()));
        }
        if !entry.preview.is_empty() {
            children.push(Node::Swatches(
                entry.preview.into_iter().map(|(_, c)| c).collect(),
            ));
        }
        out.push(Node::Card {
            tone: if entry.active {
                CardTone::Active
            } else {
                CardTone::Plain
            },
            press: (!entry.active).then_some(Press::Theme(entry.id)),
            children,
        });
    }
    out
}

/// `lines`, at most [`REPORT_LINES`] of them.
fn report(lines: Vec<String>, ui: Ui<'_>) -> Vec<String> {
    let more = lines.len().saturating_sub(REPORT_LINES);
    let mut out: Vec<String> = lines.into_iter().take(REPORT_LINES).collect();
    if more > 0 {
        out.push(ui("phoenix-section-more", &[("count", &more.to_string())]));
    }
    out
}

/// The Backup & Restore page.
pub fn backup(state: &State, ui: Ui<'_>) -> Vec<Node> {
    let plain = |key: &str| ui(key, &[]);
    let page = backup::page(&plain);
    let mut out = top(state, page.title, page.subtitle, ui);
    out.push(toned(CardTone::Warning, vec![Node::Alert(page.warning)]));
    out.push(card(vec![
        Node::Heading(plain("phoenix-backup-contents")),
        Node::Text(plain("phoenix-backup-contents-plugins")),
        Node::Text(plain("phoenix-backup-contents-theme")),
        Node::Text(plain("phoenix-backup-contents-own")),
        Node::Muted(plain("phoenix-backup-contents-never")),
    ]));
    out.push(Node::Buttons(vec![
        button(page.export_label, ButtonTone::Primary, Press::Export),
        button(page.import_label, ButtonTone::Plain, Press::Import),
    ]));
    if let Some(Pending::Restore(plan)) = &state.pending {
        let confirm = plan.confirm(ui);
        let mut lines = report(confirm.changes, ui);
        lines.extend(report(confirm.skipped, ui));
        lines.extend(confirm.restart_note);
        lines.push(confirm.warning);
        out.push(confirm_card(
            confirm.title,
            lines,
            confirm.yes,
            confirm.no,
            ButtonTone::Danger,
        ));
    }
    out
}

/// Every [`Press`] of `nodes`, in drawing order.
pub fn presses(nodes: &[Node]) -> Vec<&Press> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Switch { press, .. } => out.push(press),
            Node::Buttons(buttons) => out.extend(buttons.iter().map(|b| &b.press)),
            Node::Card {
                press, children, ..
            } => {
                out.extend(press);
                out.extend(presses(children));
            }
            Node::Columns(children) => out.extend(presses(children)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests;
