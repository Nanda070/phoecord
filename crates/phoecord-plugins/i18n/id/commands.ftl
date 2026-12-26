# The /phoecord command. Text built inside a `/phoecord <name>` subcommand's body runs as this
# plugin, so such texts of other plugins live here, with the plugin id as key prefix.
plugins-header = Plugin PhoeCord
plugin-off = Plugin `{ $id }` sedang mati. Nyalakan dengan `/phoecord toggle { $id }`.
unknown-command = Perintah `{ $name }` tidak dikenal.
toggle-unknown = Tidak ada plugin bernama `{ $id }`. Coba `/phoecord plugins`.
toggle-self = `{ $id }` tidak bisa mematikan dirinya sendiri di sini; pakai `phoecord disable { $id }`.
toggle-on = `{ $id }` sekarang aktif.
toggle-off = `{ $id }` sekarang nonaktif.
toggle-reconnect = Berlaku saat Discord tersambung ulang (Ctrl+R).
toggle-failed = Tidak bisa mengalihkan `{ $id }`: { $error }
owned-no-reply = Perintah `/phoecord { $name }` tidak berjalan. Apakah plugin sudah aktif? Nyalakan dengan `/phoecord toggle { $id }`.
# fake_deafen
fake_deafen-on = Fake deafen **aktif**: orang lain melihat kamu dibisukan dan ditulikan.
fake_deafen-off = Fake deafen **nonaktif**.
fake_deafen-unknown-state = Status `{ $state }` tidak dikenal. Pakai `on` atau `off`.

# AntiRickroll: `/phoecord rickrolls`.
anti_rickroll-none = Belum ada link rickroll yang terlihat.
anti_rickroll-header = Pesan dengan link rickroll: { $count }
anti_rickroll-line-known = { $channel } pesan { $message }: `{ $url }` adalah rickroll yang dikenal.
anti_rickroll-line-custom = { $channel } pesan { $message }: `{ $url }` cocok dengan salah satu filter rickroll milikmu.

# rmcord: the command ran without the plugin handling the interaction (shown by the command plugin).
rmcord-no-reply = Perintah rmcord tidak berjalan. Apakah plugin sudah aktif? Nyalakan dengan `/phoecord toggle rmcord`.

# SilentDelete: the command ran without the plugin handling the interaction (shown by the command plugin).
silent_delete-no-reply = Perintah SilentDelete tidak berjalan. Apakah plugin sudah aktif? Nyalakan dengan `/phoecord toggle silent_delete`.
voice_chat_utilities-no-reply = Tidak ada yang ditampilkan: jalankan sebagai `/phoecord vcu`.
# QuestMaster: `/phoecord quests`.
quest_master-opening = Membuka jendela QuestMaster.
quest_master-starting = QuestMaster sedang mulai; progres masuk ke log PhoeCord.
quest_master-already = QuestMaster sudah berjalan. `/phoecord quests status` menampilkannya; `/phoecord quests retry` memulainya ulang.
quest_master-stopping = QuestMaster sedang berhenti.
quest_master-not-running = QuestMaster tidak sedang berjalan.
quest_master-retry = QuestMaster mulai ulang sebentar lagi; lalu pilih quest dengan `/phoecord quests start`.
quest_master-claiming = Mengklaim hadiah `{ $id }`; hasilnya masuk ke log.
quest_master-claim-none = `{ $id }` tidak punya hadiah untuk diklaim.
quest_master-claim-missing = Sebutkan nama quest: `/phoecord quests claim <quest id>`.
quest_master-unknown-action = Aksi `{ $action }` tidak dikenal. Pakai open, list, start, stop, status, claim, atau retry.
quest_master-list-empty = Belum ada quest yang dimuat; sedang memuat sekarang. Jalankan perintah lagi sebentar lagi.
quest_master-list-header = Quest: { $count }
quest_master-list-line = `{ $id }` { $name }: { $type }, { $label }: { $reward }
quest_master-status-header = QuestMaster: { $phase }, putaran #{ $loop }
quest_master-status-empty = Belum ada tugas.
quest_master-status-line = `{ $id }` { $name }: { $type }, { $state }, { $cur }/{ $max }
quest_master-phase-idle = tidak berjalan
quest_master-phase-loading = memuat quest
quest_master-phase-picker = menunggu `/phoecord quests start`
quest_master-phase-running = berjalan
quest_master-phase-finished = siklus selesai
quest_master-st-queue = dalam antrean
quest_master-st-pending = tertunda
quest_master-st-running = berjalan
quest_master-st-completed = selesai
quest_master-st-claimed = diklaim
quest_master-st-failed = dibatalkan
quest_master-st-enroll = butuh tindakan: terima quest di Discord
quest_master-st-claimable = selesai, klaim dengan `/phoecord quests claim { $id }`
quest_master-st-claim-waiting = mengklaim...
quest_master-st-claim-failed = butuh tindakan: cek Discord untuk captcha
quest_master-consent-none = Tidak ada otorisasi yang menunggu jawaban.
quest_master-consent-other = Otorisasi yang menunggu adalah untuk aplikasi `{ $id }`.
quest_master-consent-yes = Mengotorisasi aplikasi `{ $id }` untuk quest pencapaian.
quest_master-consent-no = Tidak mengotorisasi aplikasi `{ $id }`.
