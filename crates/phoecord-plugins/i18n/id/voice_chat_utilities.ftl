# VoiceChatUtilities: log lines.
voice_chat_utilities-done = { $action } di channel { $channel } selesai: { $count } anggota, { $failed } gagal
voice_chat_utilities-failed = VoiceChatUtilities gagal dijalankan untuk pengguna { $user }: { $error }

# Settings tab labels (2.4.2)
setting-wait-after = Tindakan sebelum jeda
setting-wait-seconds = Jeda, dalam detik

# The channel menu entry and its windows
menu-voice-tools = Alat Suara
voice_chat_utilities-window-count = Anggota selain kamu: { $count }
voice_chat_utilities-button-disconnect = Putuskan semua
voice_chat_utilities-button-mute = Bisukan semua
voice_chat_utilities-button-unmute = Aktifkan mikrofon semua
voice_chat_utilities-button-deafen = Deafen semua
voice_chat_utilities-button-undeafen = Lepas deafen semua
voice_chat_utilities-button-move = Pindahkan semua ke…
voice_chat_utilities-no-target = Server ini tidak memiliki channel suara lain.
voice_chat_utilities-not-voice-menu = Ini bukan channel suara.
voice_chat_utilities-window-close = Tutup
# The `/phoecord` answers.
voice_chat_utilities-started = Memulai { $action } untuk { $count } anggota di <#{ $channel }>.
voice_chat_utilities-stopped = Menghentikan { $count } tugas yang sedang berjalan.
voice_chat_utilities-idle = Tidak ada tindakan channel suara yang sedang berjalan.
voice_chat_utilities-status-line = { $action } di <#{ $channel }>: { $done } dari { $count } selesai.
voice_chat_utilities-bad-action = Tindakan `{ $action }` tidak dikenal. Gunakan disconnect, mute, unmute, deafen, undeafen, move, stop, atau status.
voice_chat_utilities-need-channel = Berikan channel suara sebagai ID atau mention.
voice_chat_utilities-unknown-channel = Channel `{ $channel }` tidak dikenal.
voice_chat_utilities-not-voice = <#{ $channel }> bukan channel suara atau stage.
voice_chat_utilities-need-target = Move memerlukan channel suara tujuan.
voice_chat_utilities-bad-target = `{ $channel }` bukan channel suara lain di server yang sama.
voice_chat_utilities-empty = Tidak ada siapa pun di <#{ $channel }>.
voice_chat_utilities-nobody = Tidak ada siapa pun selain kamu di <#{ $channel }>.
