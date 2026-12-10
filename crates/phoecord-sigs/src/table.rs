//! The signature names of `signatures/phoenix.toml` that a structural locator also finds, so a
//! Discord build without a table of its own (2.0.x Stable and Canary) still gets those hooks.
//!
//! Each name here was checked against the AOB table of 0.1.0.2498: the structural value equals the
//! table's (`phoecord check` on that build prints both). A name whose locator misses stays a miss
//! for that name only; the loader then falls back to the build's table, when it has one.

use crate::{Found, index::Index, locate};

/// The table names [`locate`] covers, in the order it reports them.
pub const NAMES: &[&str] = &[
    "element_div",
    "element_into_any",
    "element_push_child",
    "element_style",
    "element_text",
    "element_input_bar",
    "element_input_into_any",
    "dismiss_build",
    "dismiss_register",
    "layer_host_render",
    "member_row_build",
    "message_menu_push",
    "settings_header",
    "settings_title",
    "settings_sidebar_push",
];

/// Every name of [`NAMES`] with its RVA (`rva` turns an address into one), or why it missed.
pub fn locate(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let mut found: Vec<(String, Found<usize>)> = Vec::new();
    let mut put = |name: &str, value: Found<usize>| found.push((name.to_owned(), value.map(rva)));

    let gpui = locate::gpui::gpui(ix);
    let from_gpui = |pick: fn(&locate::gpui::Gpui) -> Option<usize>| {
        gpui.as_ref()
            .map_err(Clone::clone)
            .and_then(|g| pick(g).ok_or_else(|| "not on this build".to_owned()))
    };
    put("element_div", from_gpui(|g| Some(g.div_new)));
    put("element_into_any", from_gpui(|g| Some(g.div_into_any)));
    put("element_push_child", from_gpui(|g| g.div_push_any));
    put("element_style", from_gpui(|g| Some(g.div_style_mut)));
    put("element_text", from_gpui(|g| g.str_into_any));

    let fields = locate::fields::text_fields(ix);
    put(
        "element_input_bar",
        fields
            .as_ref()
            .map(|f| f.text_input_new)
            .map_err(Clone::clone),
    );
    put(
        "element_input_into_any",
        fields
            .as_ref()
            .map(|f| f.text_input_into_any)
            .map_err(Clone::clone),
    );

    let dismiss = locate::dismiss_stack::dismiss_stack(ix);
    put(
        "dismiss_build",
        dismiss.as_ref().map(|d| d.build).map_err(Clone::clone),
    );
    put(
        "dismiss_register",
        dismiss.as_ref().map(|d| d.register).map_err(Clone::clone),
    );

    put("layer_host_render", locate::settings::settings_layer(ix));
    put(
        "member_row_build",
        locate::rows::member_row(ix).map(|row| row.func),
    );
    put(
        "message_menu_push",
        locate::menu::message_context_menu(ix).map(|menu| menu.vec_push),
    );

    let section = locate::settings::settings_section(ix);
    let title = section
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|s| locate::settings::settings_title(ix, s.page_offset));
    put(
        "settings_header",
        title.as_ref().map(|t| t.header).map_err(Clone::clone),
    );
    put(
        "settings_title",
        title.as_ref().map(|t| t.name).map_err(Clone::clone),
    );
    put(
        "settings_sidebar_push",
        section
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|s| locate::settings::settings_sidebar_rows(ix, s.page_offset))
            .map(|rows| rows.push),
    );
    found
}
