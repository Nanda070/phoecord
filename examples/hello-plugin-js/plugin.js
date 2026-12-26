/**
 * @id hello_plugin_js
 * @name Hello (JavaScript example)
 * @version 0.1.0
 * @description Counts new messages, and shouts yours when they end with "!!"
 * @author PhoeCord
 * @events MESSAGE_CREATE, rest_request:POST /channels/{id}/messages
 * @rights kv
 * @setting shout = { kind = "bool", default = true, label = "Shout messages that end with !!" }
 */
export default {
    onEvent(event, host) {
        if (event.name === "MESSAGE_CREATE") {
            const seen = (host.kvGet("seen") ?? 0) + 1;
            host.kvSet("seen", seen);
            // The id only: what people write stays out of the log.
            host.log(`message #${seen}: ${event.payload.id} in channel ${event.payload.channel_id}`);
            return;
        }

        // Your own message on its way to Discord.
        const message = event.payload;
        if (host.setting("shout") !== false && message?.content?.endsWith("!!")) {
            message.content = message.content.toUpperCase();
            return event; // "I changed it"
        }
    },
};
