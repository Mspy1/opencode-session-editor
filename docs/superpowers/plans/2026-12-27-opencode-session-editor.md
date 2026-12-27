# OpenCode Session Editor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** OpenCode'un SQLite veritabanındaki oturumları gezip kullanıcı/asistan metinlerini düzenleyebilen, değişiklikleri OpenCode'un görebileceği şekilde kaydeden Rust masaüstü GUI uygulaması.

**Architecture:** `db.rs` tüm SQLite okuma/yazma/yedekleme işini ve birim testlerini taşır; `app.rs` egui durum makinesi ve arayüzü çizer; `main.rs` veritabanı yolunu çözüp `eframe` penceresini açar. Metinler `session_message.data.text` (kullanıcı) ve `session_part.data.text` (asistan, `type='text'`) alanlarındadır.

**Tech Stack:** Rust (MSVC), `eframe`/`egui`, `rusqlite` (`bundled`, `backup`), `serde_json`, `chrono`, `tempfile` (dev).

**Spec:** `docs/superpowers/specs/2026-12-27-opencode-session-editor-design.md`

## Global Constraints

- Yalnızca `user` mesaj metni ve `assistant` `text` parçası düzenlenebilir; `reasoning`, `tool`, `system`, `synthetic`, `compaction`, `idle` salt okunurdur.
- Veritabanı `OPENCODE_DB` yoksa `~/.local/share/opencode/opencode.db`.
- Bağlantıda `busy_timeout(5000)`; okuma ve yazma dışında uzun süreli transaction tutulmaz.
- İlk yazmadan önce aynı dizine `opencode.db.bak-<YYYYMMDD-HHMMSS>` yedeği alınır.
- Kaydetme tek `UPDATE` transaction'ıdır; `changes() == 1` değilse geri alınır ve hata döner.
- Güncelleme `data` JSON'unun diğer alanlarını korur, `time_updated = now_ms` yazar.
- Kullanıcıya gösterilen tüm metinler Türkçe; kod tanımlayıcıları İngilizce.

## Review Focus

- Boş metin veya yalnızca boşluk içeren mesajlar: kaydetme çökmez, boş metin geçerli UTF-8 olarak yazılır.
- Bozuk/JSON olmayan `data` satırı: oturum yükleme çökmez, o kayıt atlanır veya "okunamadı" olarak gösterilir.
- Türkçe karakter ve çok satırlı metin: JSON kaçışları ve `json_set` bozmadan yuvarlak geri döner.
- Veritabanı başka bağlantı tarafından kilitliyken kaydetme: tampon kaybolmaz, anlaşılır hata gösterilir.
- Oturumda hiç mesaj yoksa veya seçili oturum silinmişse: arayüz boş durum gösterir, çökmez.

---

### Task 1: Rust projesi ve bağımlılıklar

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `src/main.rs`, `src/db.rs`, `src/model.rs`, `src/app.rs`

**Interfaces:**
- Produces: derlenebilir `opencode-editor` crate'i; `cargo test` ve `cargo run` çalışır.

- [ ] **Step 1:** `rustup` kur (`winget install --id Rustlang.Rustup -e --accept-source-agreements --accept-package-agreements` veya rustup-init) ve `rustc --version`, `cargo --version` çıktısını doğrula (MSVC toolchain varsayılan).
- [ ] **Step 2:** Proje dizininde `cargo init --name opencode-editor`; `.gitignore`'a `target/` ekle.
- [ ] **Step 3:** `cargo add eframe rusqlite --features rusqlite/bundled,rusqlite/backup`, `cargo add serde_json chrono`, `cargo add --dev tempfile`; `cargo check` başarılı olmalı.
- [ ] **Step 4:** Boş modül iskeletlerini oluştur (`db`, `model`, `app`) ve `cargo test` çalıştığını doğrula.
- [ ] **Step 5:** Git deposu başlat ve commit et (`.git` yoksa `git init`).

### Task 2: Veri modeli ve okuma (`model.rs`, `db.rs`)

**Files:**
- Create/Modify: `src/model.rs`, `src/db.rs`

**Interfaces:**
- Produces:
  - `pub struct SessionSummary { pub id: String, pub title: String, pub directory: String, pub updated_ms: i64 }`
  - `pub struct MessageItem { pub id: String, pub seq: i64, pub role: String, pub created_ms: i64, pub parts: Vec<PartItem> }`
  - `pub struct PartItem { pub ordinal: i64, pub kind: String, pub editable: bool, pub text: String }`
  - `pub enum TextTarget { UserMessage { message_id: String }, AssistantPart { message_id: String, ordinal: i64 } }`
  - `pub fn open_db(path: &Path) -> rusqlite::Result<Connection>`
  - `pub fn list_sessions(conn: &Connection) -> rusqlite::Result<Vec<SessionSummary>>` (güncelleme zamanına göre azalan)
  - `pub fn load_messages(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<MessageItem>>`
  - `pub fn filter_sessions<'a>(sessions: &'a [SessionSummary], query: &str) -> Vec<&'a SessionSummary>` (başlık/dizin, büyük/küçük harf duyarsız)

- [ ] **Step 1:** Geçici veritabanı kuran test yardımcısı ve başarısız testleri yaz: oturumların sıralanması/aranması; kullanıcı metninin `session_message.data.text` alanından, asistan metninin `session_part` `type='text'` içinden gelmesi; `reasoning`/`tool` parçalarının salt okunur işaretlenmesi; bozuk JSON satırının yüklemeyi çökertmemesi; mesajsız oturumun boş liste dönmesi; boş/boşluk metin ve Türkçe karakterin aynen okunması.
- [ ] **Step 2:** `cargo test` ile testlerin derlenip başarısız olduğunu gör.
- [ ] **Step 3:** `model.rs` ve `db.rs` içinde yukarıdaki API'yi implemente et. `load_messages`: önce `session_message` satırlarını `seq` sırasıyla al; `user`/`system`/`synthetic` metnini `data.text`'ten, `compaction` özetini `data.summary`'den oku (salt okunur); `assistant` için `session_part` satırlarını `ordinal` sırasıyla ekle (`text` düzenlenebilir; `reasoning`/`tool` salt okunur, `tool` için ad + durum özeti). JSON çözümlenemeyen satırı atla.
- [ ] **Step 4:** `cargo test` ile tüm testlerin geçtiğini doğrula.
- [ ] **Step 5:** Commit.

### Task 3: Güncelleme ve yedekleme (`db.rs`)

**Files:**
- Modify: `src/db.rs`

**Interfaces:**
- Produces:
  - `pub fn backup_database(conn: &Connection, backup_path: &Path) -> rusqlite::Result<()>`
  - `pub fn update_text(conn: &Connection, target: &TextTarget, new_text: &str, now_ms: i64) -> rusqlite::Result<()>`
  - `pub fn backup_path_for(db_path: &Path, now: chrono::DateTime<chrono::Local>) -> PathBuf`

- [ ] **Step 1:** Başarısız testleri yaz: kullanıcı metni güncellenince `text` değişir, diğer JSON alanları (`time`, `files`, `agents`) ve `type`/`seq` korunur, `time_updated` güncellenir; asistan `text` parçası güncellenir ve `native` gibi diğer alanlar korunur; `reasoning`/`tool` hedefi `Err` döner; olmayan mesaj/parça `Err` döner ve satır değişmez; boş metin ve Türkçe/çok satırlı metin yuvarlak geri döner; başka bağlantı kilitlemişken kısa `busy_timeout` ile güncelleme `Err` döner ve tampon korunur (db katmanı açısından satır değişmez); `backup_database` geçerli, okunabilir ve güncel veriyi içeren bir yedek dosyası üretir; `backup_path_for` biçimi `opencode.db.bak-YYYYMMDD-HHMMSS`.
- [ ] **Step 2:** `cargo test` ile başarısızlığı doğrula.
- [ ] **Step 3:** `serde_json::Value` ile `data`yı okuyup `text` alanını değiştir, `serde_json::to_string` ile yaz; `json_set` yerine bu yöntemi kullan (JSON'un diğer alanlarını ve sayı biçimlerini korumak için `Value` yeterli; testlerde diğer alanların eşitliği doğrulanır). Transaction içinde `UPDATE ... WHERE ...` çalıştır, `changes() != 1` ise `Err` döndür. Yedek için `rusqlite::backup::Backup` kullan.
- [ ] **Step 4:** `cargo test` ile tüm testlerin geçtiğini doğrula.
- [ ] **Step 5:** Commit.

### Task 4: Uygulama durumu (`app.rs`) ve GUI

**Files:**
- Modify: `src/app.rs`, `src/main.rs`

**Interfaces:**
- Consumes: Task 2–3 API'leri.
- Produces: `pub struct EditorApp` ve `pub fn run(conn: Connection, db_path: PathBuf) -> eframe::Result<()>`; `EditorApp` alanları: `conn`, `db_path`, `sessions`, `search`, `selected_session: Option<String>`, `messages`, `editing: Option<EditState>`, `status: String`, `backup_done: bool`, `startup_error: Option<String>`.

- [ ] **Step 1:** `app.rs` içinde `filter_sessions` testini (Task 2'deki fonksiyon) kullanan ve düzenleme durumunu yöneten küçük bir birim testi yaz: `begin_edit` hedefi ve mevcut metni tampona alır; `cancel_edit` tamponu temizler; `save_edit` başarılıysa mesajlar yeniden yüklenir ve tampon kapanır; başarısızsa tampon korunur ve `status` hata içerir. `save_edit` testi geçici veritabanı ile `conn` üzerinden çalışır.
- [ ] **Step 2:** Testlerin başarısız olduğunu gör.
- [ ] **Step 3:** `EditorApp` durum makinesini ve `eframe::App::update` arayüzünü yaz: sol panelde arama kutusu ve oturum listesi (başlık, dizin, tarih); ortada seçili oturumun mesaj kartları (rol etiketi, düzenlenebilir/salt okunur işareti, metin); düzenlenebilir öğede "Düzenle" düğmesi; sağ/alt panelde çok satırlı `TextEdit` ile düzenleme, "Kaydet"/"İptal" düğmeleri; üstte durum çubuğu ve veritabanı yolu; hata varsa kırmızı uyarı. İlk kayıttan önce `backup_database` çağrılıp `backup_done = true` yapılır; hata olursa kayıt yapılmaz.
- [ ] **Step 4:** `main.rs`: `OPENCODE_DB` ortam değişkeni veya `%USERPROFILE%\.local\share\opencode\opencode.db`; `USERPROFILE` yoksa `HOME`; dosya yoksa hata penceresi. `eframe::run_native` ile 1200x800 pencere başlat.
- [ ] **Step 5:** `cargo test` ve `cargo build --release` başarılı; uygulamayı başlatıp pencerenin açıldığını doğrula, sonra kapat.
- [ ] **Step 6:** Commit.

### Task 5: Gerçek veri ve OpenCode görünürlüğü doğrulaması, README

**Files:**
- Create: `README.md`

**Interfaces:**
- Produces: kullanıcı kılavuzu ve doğrulama notları.

- [ ] **Step 1:** Gerçek veritabanının kopyasını geçici klasöre al; uygulamanın DB katmanını kopya üzerinde bir test/örnek ile okuyup oturum sayısını gerçek sayıyla karşılaştır. Gerçek veritabanında mevcut sohbetleri değiştirme.
- [ ] **Step 2:** OpenCode'da görünürlüğü denemek için API üzerinden geçici bir oturum açıp tek mesaj gönder; uygulamanın `update_text` fonksiyonuyla bu oturumun metnini değiştir; OpenCode sunucusunun mesaj listesi uç noktasının değişikliği döndürdüğünü doğrula; TUI'de oturumu kapatıp açmanın yeterli olup olmadığını gözlemle. Deneme oturumunu sonra sil.
- [ ] **Step 3:** `README.md` yaz: ne yapar, gereksinimler, `cargo run --release`, yedek ve güvenlik uyarısı, düzenlenebilir/salt okunur türler, OpenCode'da görünürlük için ne yapılacağı, bilinen sınırlar (yalnızca yerel DB, çalışan oturumda düzenlememe önerisi).
- [ ] **Step 4:** `cargo fmt --check`, `cargo test`, `cargo build --release` son kontrolü ve commit.
