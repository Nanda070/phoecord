# rmcord: answers of `/phoecord rmcord` and the progress lines of the script.
rmcord-warning = Peringatan: mengotomatiskan tindakan di akun pengguna dapat melanggar Ketentuan Layanan Discord. Akun kamu dapat terkena batas laju, ditangguhkan, atau di-ban, dan pesan yang terhapus hilang selamanya. Kamu menggunakannya dengan risiko sendiri; penulis tidak berafiliasi dengan Discord dan tidak bertanggung jawab.
rmcord-help = **rmcord**: hapus pesan kamu sendiri secara massal. Pilih kontrol dengan `action`:
    `start` menghapus di `channels` (ID, dipisahkan koma atau spasi). Filter: `from` dan `to` (YYYY-MM-DDTHH:MM dalam waktu lokal kamu, atau YYYY-MM-DD), `types` (text, image, video, link, embed, sound, file, sticker; bawaan semua), `regex` dengan `mode` (`include` menghapus yang cocok, `exclude` menghapus sisanya).
    `schedule` memakai opsi yang sama ditambah `at` dan mulai saat itu. `cancel` membatalkan jadwal.
    `pause`, `resume`, dan `stop` mengendalikan proses; `status` menampilkan jumlah, channel, dan ETA; `log` menampilkan baris progres terbaru.
    Pesan dihapus satu per satu: satu halaman pencarian setiap 10 d, satu penghapusan setiap 0.6 d, lebih lambat setelah batas laju Discord.
rmcord-not-signed-in = Belum masuk: tunggu gateway terhubung, lalu coba lagi.
rmcord-no-channels = Berikan setidaknya satu ID channel di `channels`.
rmcord-already-running = Penghapusan sedang berjalan. Hentikan dulu dengan `/phoecord rmcord stop`.
rmcord-started = Mulai menghapus pesan kamu di { $count } channel. Pantau dengan `/phoecord rmcord status`.
rmcord-schedule-failed = Tidak dapat menyetel timer: { $error }
rmcord-need-at = Berikan `at` (YYYY-MM-DDTHH:MM, waktu lokal kamu).
rmcord-schedule-past = Waktu tersebut sudah lewat.
rmcord-scheduled = Dijadwalkan pada { $when }.
rmcord-schedule-cancelled = Jadwal dibatalkan.
rmcord-nothing-scheduled = Tidak ada yang dijadwalkan.
rmcord-nothing-running = Tidak ada penghapusan yang sedang berjalan.
rmcord-paused = Dijeda.
rmcord-resumed = Dilanjutkan.
rmcord-stopped = Dihentikan.
rmcord-bad-date = Tanggal tidak valid: `{ $value }`. Gunakan YYYY-MM-DDTHH:MM (waktu lokal kamu) atau YYYY-MM-DD.
rmcord-bad-type = Jenis pesan tidak dikenal `{ $type }`. Jenis: text, image, video, link, embed, sound, file, sticker.
rmcord-bad-mode = Mode tidak dikenal `{ $mode }`. Gunakan `include` atau `exclude`.
rmcord-bad-action = Tindakan tidak dikenal `{ $action }`. Gunakan start, schedule, cancel, pause, resume, stop, status, log, atau help.
rmcord-bad-regex = `regex` tidak dapat dikompilasi ({ $error }), jadi tidak ada yang dimulai dan tidak ada yang dihapus. Look-around dan back-reference tidak didukung.
rmcord-empty-filter = Filter `{ $filter }` kosong, jadi tidak ada yang dimulai dan tidak ada yang dihapus. Isi nilainya atau biarkan kosong.
rmcord-mode-alone = `mode` hanya bekerja dengan `regex`, jadi tidak ada yang dimulai dan tidak ada yang dihapus. Tambahkan `regex` atau hapus `mode`.
rmcord-sched-busy = Penghapusan terjadwal dilewati: penghapusan lain masih berjalan.
rmcord-unknown = tidak diketahui
rmcord-status-idle = Belum ada penghapusan yang berjalan.
rmcord-state-running = berjalan
rmcord-state-paused = dijeda
rmcord-state-stopped = dihentikan
rmcord-state-done = selesai
rmcord-status = rmcord sedang { $state }: { $deleted } dari { $total } dihapus, { $failed } gagal. Jeda pencarian { $search } ms, jeda hapus { $delete } ms.
rmcord-status-channel = Channel: { $channel }
rmcord-status-eta = ETA untuk channel ini: { $eta }
rmcord-status-scheduled = Dijadwalkan pada { $when } ({ $count } channel).
rmcord-log-empty = Belum ada baris progres.
rmcord-log-searching = Mencari di { $label }...
rmcord-log-not-found = Channel { $id } tidak ditemukan, dilewati.
rmcord-log-archived = Thread diarsipkan dan tidak dapat dibuka lagi, melewati pesan.
rmcord-log-delete-limited = Batas laju tercapai, menunggu { $wait }d. Jeda hapus dinaikkan ke { $delay }ms.
rmcord-log-delete-retry = Hapus gagal ({ $status }), mencoba lagi... ({ $n }/{ $max })
rmcord-log-search-limited = Batas laju pencarian tercapai, menunggu { $wait }d. Jeda pencarian dinaikkan ke { $delay }ms.
rmcord-log-not-indexed = Channel belum diindeks, menunggu...
rmcord-log-search-error = Error pencarian ({ $status }), melewati { $label }.
rmcord-log-index-updating = Indeks pencarian sedang diperbarui ({ $total } hasil tertunda), menunggu...
rmcord-log-no-more = Tidak ada lagi pesan di { $label }.
rmcord-log-skipped = Melewati { $count } pesan terfilter/tidak dapat dihapus, halaman berikutnya...
rmcord-log-paused = Dijeda.
rmcord-log-resumed = Dilanjutkan.
rmcord-log-stopped = Dihentikan oleh pengguna.
rmcord-log-done = Semua selesai!
rmcord-log-deleted = Dihapus di { $channel } ({ $when }): { $content }
rmcord-log-failed = Tidak terhapus di { $channel } ({ $when }), { $reason }: { $content }

# The channel menu entry and its windows
menu-rmcord-delete = Hapus Pesan Kamu
rmcord-confirm = Hapus semua pesan kamu di { $channel } (dan di thread-nya)? Tindakan ini tidak dapat dibatalkan.
rmcord-window-delete = Hapus
rmcord-window-cancel = Batal
rmcord-window-stop = Hentikan
rmcord-window-close = Tutup
rmcord-no-window = Jendela tidak dapat ditampilkan, jadi tidak ada yang dihapus.

# What a run left in place, and why (#541)
rmcord-log-gone = Sudah dihapus (indeks pencarian tertinggal), melanjutkan.
rmcord-log-index-stuck = Pencarian masih mencantumkan { $total } pesan di { $label } tetapi tidak mengembalikan satu pun: menyerah pada channel ini.
rmcord-log-threads = Mencari thread di { $label }...
rmcord-log-threads-found = { $count } thread dari { $label } untuk dicari.
rmcord-log-threads-error = Tidak dapat memuat daftar thread yang diarsipkan dari { $label } ({ $status }).
rmcord-log-unarchived = Membuka kembali thread yang diarsipkan { $id } untuk menghapus di dalamnya.
rmcord-log-unarchive-failed = Tidak dapat membuka kembali thread yang diarsipkan { $id } (terkunci atau tidak punya izin).
rmcord-kept-system = { $count } pemberitahuan klien (pesan sistem tidak dapat dihapus)
rmcord-kept-archived = { $count } di thread yang diarsipkan
rmcord-kept-no-access = { $count } ditolak Discord (tidak ada akses atau izin)
rmcord-kept-failed = { $count } gagal dengan error { $status }
rmcord-kept-no-answer = { $count } gagal tanpa jawaban dari Discord
rmcord-kept-unreachable = { $count } tercantum di pencarian tetapi tidak pernah dikembalikan
rmcord-report = { $deleted } pesan dihapus ({ $gone } sudah hilang).
rmcord-report-all = Tidak ada pesan kamu yang tersisa.
rmcord-report-kept = Tersisa { $count }: { $reasons }.
rmcord-report-filtered = { $count } dilewati oleh filter kamu.

# The title bar's button (#541)
rmcord-title-button = 🗑 rmcord
rmcord-title-idle = Buka channel dan klik tombol ini lagi untuk menghapus pesan kamu di sana, atau klik kanan channel: Hapus Pesan Kamu. `/phoecord rmcord` memiliki filter dan jadwal.
rmcord-title-running = 🗑 rmcord: menghapus (jeda / hentikan)
rmcord-title-paused = 🗑 rmcord: dijeda (lanjutkan / hentikan)
menu-rmcord-running = Hapus Pesan Kamu: jeda / hentikan
rmcord-window-pause = Jeda
rmcord-window-resume = Lanjutkan
rmcord-progress = { $deleted } dari { $total } dihapus.
