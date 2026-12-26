# KeywordNotify: the notification and `/phoecord keywords`.
keyword_notify-plugin-title = KeywordNotify
keyword_notify-invalid = { $count } kata kunci bukan ekspresi reguler yang valid dan dilewati.
keyword_notify-title = "{ $text }" di { $place }
keyword_notify-header = **Kecocokan kata kunci terakhir**
keyword_notify-line = "{ $text }" di { $place }, { $author }: { $link }
keyword_notify-none = Belum ada kecocokan kata kunci.

# Settings tab labels (2.4.2)
setting-keyword-notify-keywords = Kata kunci (satu per entri; /regex/flags untuk regex)
setting-keyword-notify-whole-words = Kata utuh saja
setting-keyword-notify-scope = Server yang dipantau
setting-keyword-notify-scope-option-picked = Server pilihan
setting-keyword-notify-scope-option-all = Semua server
setting-keyword-notify-servers = Server pilihan (ID)

# `/phoecord keyword` (Android, 5.4.2)
keyword_notify-server = server { $id }
keyword_notify-words = Kata kunci: { $words }
keyword_notify-no-words = Belum ada kata kunci. Gunakan `/phoecord keyword action:add word:phoecord`.
keyword_notify-missing = `{ $word }` tidak ada di daftar.
keyword_notify-bad = `{ $word }` tidak bisa jadi kata kunci: diawali # atau bukan ekspresi reguler yang valid.
keyword_notify-usage = Gunakan `action:add` atau `action:remove` dengan `word`, `action:list`, atau `action:watch` dan `action:unwatch` untuk server tempat kamu berada.
keyword_notify-not-saved = Daftar tidak tersimpan: { $error }
keyword_notify-no-server = Gunakan ini di server, bukan di DM.
keyword_notify-watch-all = Memantau semua server.
keyword_notify-watch-some = Server yang dipantau: { $count }
keyword_notify-watch-none = Belum ada server yang dipantau. Gunakan `/phoecord keyword action:watch` di salah satu server, atau pilih "Semua server" di pengaturan KeywordNotify.
