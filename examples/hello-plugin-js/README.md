# Hello (JavaScript): a plugin in one file

[`plugin.js`](plugin.js) counts new messages in the plugin's store and logs their ids, and turns your own message into capitals when it ends with `!!` (a setting switches that off). No Node.js and no build: `phoecord install plugin.js`.

How it works, the header and every call: [`docs/plugins/javascript.md`](../../docs/plugins/javascript.md). Test: `cargo test --release -p phoecord-plugin-runtime --test js`.
