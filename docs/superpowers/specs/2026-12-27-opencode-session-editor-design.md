# OpenCode Session Editor — Tasarım

## Amaç

OpenCode'un yerel SQLite veritabanındaki oturumları gezmek, mesaj metinlerini okumak ve
kullanıcı/asistan metinlerini düzenlemek için Rust ile yazılmış masaüstü GUI uygulaması.
Düzenlenen metinler OpenCode arayüzünde görünmelidir.

## Kapsam

- `opencode.db` içindeki tüm oturumları listeleme (başlık, dizin, güncelleme zamanı, arama).
- Seçilen oturumun mesajlarını ve parçalarını okuma:
  - Kullanıcı mesajı metni: `session_message.data.text`
  - Asistan metni: `session_part` (`type = 'text'`) içindeki `data.text`
  - Salt okunur bağlam: `reasoning`, `tool`, `system`, `synthetic`, `compaction`, `idle`
- Kullanıcı mesajı, asistan `text` ve asistan `reasoning` (thinking) parçaları ile sıkıştırma
  özetini (`compaction.summary`) düzenleme; `tool`, `system`, `synthetic`, `idle` salt okunur.
- Kaydetmede:
  - Yazma öncesi yalnızca değişen kaydın eski değerini içeren tek satırlık geri alma kaydı
    (`opencode.db.undo.jsonl`); tam SQLite yedeği (`opencode.db.bak-<zaman>`) yalnızca içe aktarma öncesi.
  - `busy_timeout` + tek `UPDATE` transaction'ı; `time_updated` güncelleme.
  - Kaydetme sonrası tüm oturum yeniden okunmaz; bellek içindeki ilgili metin güncellenir.
  - Mesaj okuma SQLite `json_extract` ile yalnızca gerekli alanları çeker (büyük `native`/araç JSON'u atlanır).
  - JSON'un diğer alanlarını koruma (`serde_json::Value`).
  - Kayıt sonrası oturumu yeniden yükleme ve durum mesajı gösterme.
- Değişikliklerin OpenCode'da görünmesi: OpenCode açık oturumu yeniden açıldığında
  veritabanından yeniden okuyup göstermelidir; bu davranış ayrıca doğrulanacaktır.
- Kaydedilmemiş değişiklik varken oturum değiştirme, başka metne geçme ve yenileme engellenir.
- Kaydetme arka planda çalışır; her kayıtta hafif geri alma kaydı alınır, tam veritabanı yedeği yalnızca
  içe aktarma öncesi çakışmasız (`-1`, `-2` ekli) zaman damgalı dosya olarak alınır.
- Taşınabilir sürüm: tek `.exe`, CRT statik; `OPENCODE_DB` yoksa `.exe` yanındaki `opencode.db`,
  o da yoksa kullanıcı profilindeki varsayılan veritabanı kullanılır.
- Dışa/içe aktarma yalnızca oturum bazındadır (tüm veritabanı değil): seçili tek oturum OpenCode aktarım
  biçiminde (`info` + `messages`) JSON dosyasına yazılır; düzenlenen dosya içe aktarıldığında yeni
  `ses_`/`msg_` kimlikleriyle yeni bir oturum oluşturulur, eksik proje kaydı gerekiyorsa oluşturulur,
  içe aktarma öncesi yedek alınır.
- Arayüz: açık tema; üstte başlık/durum/veritabanı yolu, solda oturumlar (arama + dışa/içe aktar),
  ortada mesaj kartları (rol, tarih, Thinking/Düzenleniyor etiketleri, metin arama), sağda düzenleme
  paneli (Cevap/Thinking sekmeleri, Kaydet/İptal). Oturum seçildiğinde mesaj listesi en yeni mesaj
  altta görünecek şekilde otomatik en alta kaydırılır (sohbet görünümü); kullanıcı yukarı kaydırarak
  eski mesajları görür.

## Kapsam Dışı

- Mesaj ekleme/silme, oturum oluşturma/silme.
- Ağ üzerinden uzak oturumlara erişim.
- OpenCode sunucusunun HTTP API'sini değiştirme veya protokol tersine mühendisliği.
- Araç (`tool`), sistem ve sentetik kayıtlarını düzenleme.

## Yaklaşımlar

- **Terminal TUI (ratatui):** Hafif ve hızlı; ancak kullanıcı masaüstü GUI istedi.
- **Masaüstü GUI (eframe/egui):** Tek Rust ikilisi, native pencere, hızlı geliştirme ve
  yeterli performans. **Seçilen yaklaşım.**
- **Web tabanlı arayüz:** Ek çalışma zamanı ve tarayıcı bağımlılığı; gereksiz.

## Bileşenler

- `src/db.rs`: Veritabanı erişimi, oturum/mesaj okuma, yedekleme, güncelleme, birim testleri.
- `src/model.rs`: Oturum, mesaj, düzenlenebilir kayıt veri yapıları.
- `src/app.rs`: egui durumu, seçim, düzenleme tamponu, kaydetme akışı.
- `src/main.rs`: Pencere başlatma, veritabanı yolunu çözme (`OPENCODE_DB`, yoksa
  `~/.local/share/opencode/opencode.db`).

## Veritabanı Kuralları

- Bağlantı: `rusqlite` (bundled SQLite), `busy_timeout(5000)`, WAL uyumlu.
- Okuma: her oturum seçiminde taze sorgu; uzun süreli kilit tutulmaz.
- Güncelleme:
  - `data` `serde_json::Value` ile çözülür, `text` alanı değiştirilir, yeniden serileştirilir; diğer alanlar korunur.
  - Kullanıcı: `UPDATE session_message SET data = ?1, time_updated = ?2 WHERE id = ?3 AND type = 'user'`
  - Asistan (`text` veya `reasoning`): `UPDATE session_part SET data = ?1, time_updated = ?2 WHERE message_id = ?3 AND ordinal = ?4 AND type IN ('text', 'reasoning')`
  - Sıkıştırma özeti: `UPDATE session_message SET data = ?1, time_updated = ?2 WHERE id = ?3 AND type = 'compaction'` (`data.summary` alanı değiştirilir)
  - Transaction `BEGIN IMMEDIATE` ile açılır (yazma kilidi baştan alınır, `busy_timeout` beklemesi işler); `changes() == 1` doğrulanır, değilse geri alınır.
- Yedek: ilk yazmadan önce `rusqlite::backup` ile aynı dizinde zaman damgalı dosya.

## Hata Durumları

- Veritabanı yok/açılamıyor: pencere içinde anlaşılır hata.
- Kilit zaman aşımı / yazma hatası: düzenleme tamponu korunur, hata gösterilir.
- Oturum silinmiş/yenilenmiş: kayıt başarısız olursa kullanıcı bilgilendirilir.

## Test ve Doğrulama

- `cargo test`: geçici veritabanı üzerinde oturum listeleme, mesaj okuma, kullanıcı/asistan
  metni güncelleme, JSON'un diğer alanlarının korunması, yedek oluşturma, salt okunur türlerin
  reddedilmesi.
- `cargo build --release` ve uygulamanın açılabilmesi.
- Canlı veritabanının kopyası üzerinde okuma; gerçek veritabanında test için ayrı bir deneme
  oturumu kullanılır, mevcut sohbetler değiştirilmez.
- OpenCode'un değişikliği ne zaman gösterdiği gözlemlenip README'ye yazılır.

## Açık Noktalar

- Rust kurulu değil; `rustup` + MSVC araç zinciri kurulacak (VS 2022 Build Tools mevcut).
- OpenCode açık oturumu ne zaman yeniden okur: oturum değiştirme yeterli mi, yoksa uygulama
  yeniden başlatma mı gerekiyor — uygulama tamamlandıktan sonra deneysel olarak doğrulanacak.
