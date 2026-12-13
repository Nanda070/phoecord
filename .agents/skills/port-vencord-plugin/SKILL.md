---
name: port-vencord-plugin
description: Port a Vencord plugin to PhoeCord using existing traffic and Host APIs.
---

Read the root AGENTS.md and find the upstream implementation in [Vencord's plugin directory](https://github.com/Vendicated/Vencord/tree/main/src/plugins). Record its settings, defaults, user actions and copyright line. Map each behavior to a gateway event, REST event or existing Host API. If it needs a loader hook or binary research, document the missing signal in the PR and stop there.

Follow the nearest plugin under crates/phoecord-plugins/src for its manifest, event filters, rewrite and registration. Preserve upstream copyright and use the authors specified in AGENTS.md. Keep the plugin off by default. Write tests with realistic JSON payloads for changed and untouched traffic, including user-selected behavior. Add English and Russian Fluent resources, register them in I18N and update the plugin's entry in docs/PLUGINS.md. Run the pr-checklist skill.
