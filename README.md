# OpenCode Oturum Düzenleyici

OpenCode'un yerel SQLite veritabanındaki oturumları gezmek, mesajları okumak ve kullanıcı/asistan
metinlerini düzenlemek için Rust + egui (`eframe`) ile yazılmış masaüstü uygulaması.

## Ne yapar?

- Tüm OpenCode oturumlarını başlık, dizin ve son güncelleme zamanıyla listeler; başlık veya dizinde arama yapar.
- Seçilen oturumun mesajlarını sırayla gösterir:
  - **Kullanıcı metni**, **asistan metni**, **asistanın akıl yürütme (`reasoning` / thinking) metni** ve **sıkıştırma özeti (`compaction`)** düzenlenebilir.
  - **Araç (`tool`)**, **sistem/sentetik** ve **durum (`idle`)** kayıtları salt okunurdur; katlanır bölümlerde gösterilir.
- Bir metni sağdaki düzenleme paneline alıp değiştirir; `Kaydet` ile veritabanına yazar.
- Kaydetme arka planda ve tek satırlık SQLite `UPDATE` ile çalışır; tam veritabanı kopyası çıkarmaz.
  Veritabanı meşgulse pencere donmadan `busy_timeout` (5 sn) beklenir.
- Her metin düzenlemesinde yazmadan önce yalnızca değişen kaydın eski değeri aynı klasördeki
  `opencode.db.undo.jsonl` dosyasına tek satır olarak eklenir (hızlı geri alma kaydı). Tam veritabanı
  yedeği yalnızca içe aktarma öncesi alınır: `opencode.db.bak-YYYYMMDD-HHMMSS` (aynı saniyede ad varsa
  `-1`, `-2` eki; başarısız yedekleme yarım dosya bırakmaz).
- Mesaj listesi yüklenirken büyük `native`/araç JSON'ları ayrıştırılmaz; gerekli alanlar SQLite
  `json_extract` ile okunur. Kaydetme sonrası tüm oturum yeniden okunmaz, yalnızca bellekteki ilgili
  metin güncellenir.
- Kaydetme başarısız olursa (veritabanı kilitli, kayıt silinmiş, salt okunur hedef, bozuk JSON vb.)
  düzenleme tamponu kaybolmaz; hata Türkçe durum çubuğunda gösterilir.
- Kaydedilmemiş değişiklik varken oturum değiştirme, başka metne geçme veya `Yenile` engellenir; önce
  `Kaydet` ya da `İptal` gerekir.
- **Dışa Aktar...** seçili oturumu OpenCode'un oturum aktarım biçiminde (`info` + `messages`) okunaklı
  bir JSON dosyasına yazar. Metinler dosyada düz metin olarak durur; istenirse bir metin düzenleyiciyle
  değiştirilebilir.
- **İçe Aktar...** bir JSON dosyasını yeni bir oturum olarak veritabanına ekler: yeni `ses_...` ve
  `msg_...` kimlikleri üretir, mesaj/parça sırasını ve türlerini korur, proje yoksa oluşturur ve
  mevcut oturumlara dokunmaz. İçe aktarma öncesi tam veritabanı yedeği alınır. Sıkıştırma özetleri dışa
  aktarılan dosyada `summary` alanıyla bulunur; dosyada düzenlenip içe aktarılabilir. OpenCode API'sinin
  `{"data": {...}}` zarfı da kabul edilir.

## Veritabanı konumu

1. `OPENCODE_DB` ortam değişkeni (doluysa).
2. Uygulamanın (`.exe`) bulunduğu klasörde `opencode.db` varsa (taşınabilir yan dosya modu).
3. Aksi halde `%USERPROFILE%\.local\share\opencode\opencode.db` (Windows dışında `$HOME`).

Uygulama yalnızca yerel veritabanı dosyasını okur/yazar; ağ bağlantısı kullanmaz.

## Derleme ve çalıştırma

Gereksinimler: Rust (MSVC araç zinciri) ve internet (ilk derlemede bağımlılıklar için).

```powershell
cd opencode-editor
cargo run --release
```

Hazır çalıştırılabilir dosya: `target\release\opencode-editor.exe`.

**Taşınabilir sürüm (kurulum gerektirmez):** `dist\opencode-editor-portable\opencode-editor.exe`
(veya sıkıştırılmış hali `dist\opencode-editor-portable.zip`). Tek dosyadır; Visual C++ çalışma
zamanı ayrıca kurulmaz (CRT statik bağlanır). Windows'un kendi sistem DLL'leri dışında bağımlılığı yoktur.
Yanına bir `opencode.db` koyarsanız onu kullanır; koymazsanız OpenCode'un kullanıcı profilindeki
veritabanına bağlanır.

Başka bir veritabanı dosyasıyla denemek için:

```powershell
$env:OPENCODE_DB = "C:\yol\opencode.db"
.\target\release\opencode-editor.exe
```

Taşınabilir sürümü sıfırdan derlemek için:

```powershell
cargo build --release
```

## Kullanım

1. Soldaki listeden bir oturum seçin (üstteki arama kutusu başlık, ID veya dizine göre süzer).
   Oturum açıldığında en yeni mesajlar altta görünecek şekilde otomatik olarak en alta kaydırılır;
   daha eski mesajlar için yukarı kaydırın.
2. Ortadaki mesaj kartlarında düzenlenebilir metnin altındaki **Düzenle** düğmesine basın.
3. Sağdaki panelde metni düzenleyip **Kaydet**'e basın veya **İptal** ile vazgeçin.
4. Durum çubuğunda kayıt/yedek sonucu görünür. `Yenile` düğmesi oturum listesini ve seçili oturumun mesajlarını yeniden okur.
5. Sol oturum panelindeki **Dışa Aktar...** yalnızca seçili tek oturumu dosyaya alır; **İçe Aktar...**
   seçilen dosyayı yeni bir oturum olarak ekler (tüm veritabanını değil). İçe aktarılan oturum otomatik
   seçilir ve listenin en üstünde görünür.

## OpenCode'da görünürlük

Değişiklik doğrudan `opencode.db` içindeki `session_message.data` (kullanıcı) veya
`session_part.data` (asistan `text` ya da `reasoning` parçası) JSON'unun `text` alanına yazılır.
OpenCode v2.6.7 ile yapılan canlı denemede, geçici bir oturumda kullanıcı mesajına veritabanına
yazılan yeni metin OpenCode sunucusunun `GET /api/session/{id}/message` yanıtında anında göründü
(asistan ve reasoning parçaları aynı `session_part` yolunu kullanır).

Önemli notlar:

- OpenCode TUI'de zaten açık olan bir oturum kendiliğinden yenilenmeyebilir. Değişikliği görmek için
  başka bir oturuma geçip geri dönün veya OpenCode'u yeniden başlatın.
- Oturum düzenlenirken OpenCode o oturumda yanıt üretiyorsa çakışma olabilir; oturum boştayken
  düzenleme yapın. Veritabanı meşgulse uygulama 5 saniye bekler ve hata gösterir.
- Düzenlenen metin oturumun veritabanındaki içeriğini değiştirdiği için sonraki okumalarda ve
  model bağlamında da bu haliyle görünür.

## Testler

```powershell
cargo test
```

49 birim testi; geçici veritabanında oturum listeleme/arama (Türkçe İ/I dahil), mesaj okuma ve mesaj arama,
kullanıcı, asistan `text`/`reasoning` ve sıkıştırma özeti güncelleme, JSON'un diğer alanlarının korunması,
hafif geri alma kaydı, salt okunur hedeflerin reddi, bozuk JSON/sütun satırlarının atlanması, Türkçe hata eşlemesi,
kilitli veritabanında bekleme/başarısızlık davranışı, arka plan kaydetme, tam yedekleme (çakışmasız ad),
kaydedilmemiş değişiklik koruması, dışa/içe aktarma (yeni kimlikler, proje oluşturma/yeniden kullanma,
düzenlenmiş metinler ve sıkıştırma özetinin aktarılması, geçersiz dosya reddi) ve uygulama durum makinesini kapsar.

## Bilinen sınırlar

- Şema OpenCode v2.6.7 veritabanına göredir; ileride şema değişirse güncelleme gerekebilir.
- Mesaj ekleme/silme, oturum oluşturma/silme yoktur.
- Yalnızca kullanıcı mesajı ile asistanın `text` ve `reasoning` (thinking) parçaları
  düzenlenir; `tool`, `system`, `synthetic`, `compaction`, `idle` salt okunurdur.
- Yalnızca yerel veritabanı desteklenir.
- Çok uzun oturumlarda (binlerce mesaj) mesaj listesi sanallaştırılmaz; arayüz yavaşlayabilir.
