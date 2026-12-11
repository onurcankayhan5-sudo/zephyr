# Zephyr — mimari özeti

## Katmanlar
| Crate | Görev | Durum |
|---|---|---|
| `zephyr-lifecycle` | Sekme durum makinesi: Foreground / Pip / Realtime / BackgroundAudio / Throttled / Frozen / Wake / Discarded | testli |
| `zephyr-memacct` | Süreç→sekme RAM atfı (toplam korunur), geçmiş serisi, Linux örnekleyici | testli |
| `zephyr-platform` | Profil çözümleme (paylaşılan süreçte en yüksek profil), Governor, Windows EcoQoS/MemPriority/EmptyWorkingSet | mantık testli; **Windows modülü derlenmedi** |
| `zephyr-isolation` | Hassas site → özel süreç; Strict/Balanced bayrakları | testli (bayrak etkisi ölçülmedi) |
| `zephyr-adblock` | adblock-rust + çerez katmanı + imzalı site modülleri + "bozuldu" izleyici | testli; **canlı sitede denenmedi** |
| `zephyr-ext` | wasmi ile eklenti kum havuzu (yakıt, bellek, ağ izni) + Governor + tembel yükleme | testli |
| `zephyr-net` | Sekme başı token-bucket, bant ölçer, hız testi analizi | testli |
| `zephyr-sync` | Uçtan uca şifreli hesap/senkronizasyon: kasa (Argon2id + XChaCha20), kurtarma anahtarı, HLC ile LWW, e-posta OTP + oturum | testli; **sunucu ve e-posta gönderimi yok** |
| `zephyr-ramprobe` | Chrome renderer'larına donuk profili uygulayıp RAM etkisini ölçen deneme programı (Windows) | saf kısımlar testli; **Windows kısmı henüz çalıştırılmadı** |
| `zephyr-loadpolicy` | Yükleme politikası: istek sınıflama, erteleme zamanlayıcısı, takılma dedektörü, ana makine itibarı | testli; **motora bağlı değil, etkisi ölçülmedi** |
| `zephyr-cdpprobe` | Gerçek Chrome'a CDP ile bağlanan deneme araçları (dondurma, teslim testi, video izleme, öğe izleme) | CDP kısmı testli; Windows ölçümü kullanıcıda |
| `zephyr-interp` | Kare ara değerleme REFERANSI (CPU): iki yönlü blok eşleştirme + piksel iyileştirme; sentetik sahnede blend'e göre ~%81 daha az hata | testli; **gerçek videoda ve GPU'da ölçülmedi** |
| `zephyr-interp::enhance` | Netleştirme referansı (CPU): Catmull-Rom yükseltme + CAS; WGSL shader'larının doğru-cevabı | testli |
| `zephyr-ui` | Yay animasyonu, bildirim merkezi, komut paleti, kısayollar, tema (TOML), RAM paneli geometri | testli |

## Henüz YOK (sıradaki iş)
1. Kabuk: pencere + CEF gömme (HWND) + Slint/iced arayüzü
2. CEF köprüsü: `zephyr-lifecycle` kararlarını uygulama (CDP `Page.setWebLifecycleState`, WasHidden, ses/PiP olayları)
3. Üst katman bildirim penceresi (şeffaf, tıklama geçiren)
4. Kasa (şifre/kart), TOTP, passkey
5. Yerleşik çeviri (Bergamot) + canlı alt yazı (sherpa-onnx + Türkçe akışlı model)
6. Kick modülü (gerçek trafik yakalanmadan yazılamaz)

## Ölçüm
`tools/bench.ps1` ile aynı 20 site: Chrome vs Zephyr. İddia ölçülmeden vaat edilmez.

## Arayüz kararı
Kabuk: ham Win32 + tiny-skia (en düşük bellek). Chromium gömme (HWND) ve üst katman bildirim pencereleri
zaten doğrudan Win32 ister. Bedeli: yazı girişi (IME/seçim/pano) ve yazı çizimi bize ait. İlk prototipte adres çubuğu
için sistem EDIT denetimi kullanılır; ayarlar sayfaları Chromium içinde web arayüzü (zephyr://settings).
`zephyr-ui` çizimden bağımsız olduğu için çizici değiştirilebilir (Slint/iced'e dönüş mümkün).

## Hesap
Giriş e-posta kodu ile (parola sunucuya gitmez). Veriyi açan ana parola/kurtarma anahtarı yalnızca cihazdadır.
Sunucu şifreli kayıt görür; yalnızca kayıt kimliği, tür, saat ve boyut sızar.

## Ölçümler (Windows 11, Chrome 158, 64 GB RAM, her biri TEK ölçüm)
| Deney | Sonuç |
|---|---|
| Tüm sekme renderer'larına donuk profil (JS çalışırken) | 664 → 57 MB (30 sn), sistemde kullanılabilir RAM +228 MB |
| Oynayan YouTube'da güç kısma + düşük bellek önceliği | CPU 2078 → 6516 ms (3x), sayfa hatası 8x → **oynayan sekmeye dokunma** |
| Oynayan YouTube'da yalnızca küçültme | −%0..25, sayfa hatası 64k–76k → faydasız |
| Gerçek dondurma (CDP, haber sitesi, arka plan) | CPU %4,06 → %0,000; bellek 185 → 14,5 MB ve düşük kaldı |
| Uyandırma (2 sn, küçültmesiz) | ort. 641 ms CPU/kontrol (saatte ≈38 sn); bellek ilk uyandırmada 14 → 186 MB'a döndü |

| Teslim testi (donuk sayfa + 50/200/1000 ms uyandırma, WebSocket) | **Her mesaj kayboldu** (14/14, 14/14, 15/15), WebSocket her fazda koptu → WebSocket'li sekmeler dondurulamaz |
| Dondurulmamış arka plan sekmesi, WebSocket | 3/3 mesaj, ~1 ms gecikme |

## Bildirim stratejisi (ölçüme göre)
1. **Açık bağlantılı sekme** (WebSocket/SSE/WebRTC): dondurulmaz, yalnızca kısılır (`TabFacts::live_connection`).
2. **HTTP/zamanlayıcıyla yoklayan sekme**: dondur + seyrek uyandır (geri çekilmeli aralık).
3. **Hiç uyandırmadan**: Web Push. CDP'de `ServiceWorker.deliverPushMessage` var (deneysel). Yol: kendi push istemcimiz
   (örn. Mozilla autopush) + `PushManager.subscribe` kancası + RFC 8291 çözme + CDP ile service worker'a teslim. DOĞRULANMADI, PoC gerekir.

## Açık sorular / sıradaki ölçümler
- Kick kalite düşüşü: `cdpprobe --video-watch --tab kick` ile gizliyken mi, dönünce mi düşüyor?
- YouTube hover önizleme ölçüleri: `cdpprobe --watch-element "ytd-video-preview" --tab youtube`.
- Yükleme politikasının gerçek kazancı: ölçülmedi (LCP/yük süresi karşılaştırması gerekir).
- Kare ara değerleme (RIFE vb.) ve video süper çözünürlük: GPU modeli ve monitör Hz'ine bağlı, bkz. sohbet notları.

## Yeni ölçümler
| Deney | Sonuç |
|---|---|
| Kick, Chrome 158, görünür↔gizli geçişleri | 1080p kaldı, tampon sabit, oynatma kesintisiz; her dönüşte +11/+19 düşen kare. Kalite düşüşü Chrome'da **yeniden üretilemedi** (kullanıcının tarayıcısı Opera Air'e özgü olabilir, doğrulanmadı) |
| YouTube hover önizleme | 552×311 px, transform yok, konum sayfaya göre değişiyor (üst öğe zinciri bir sonraki ölçümde) |
| Kare ara değerleme, sentetik sahne (hata MAE) | blend 0.0187 · blok(8) 0.0101 · blok(4) 0.0048 · piksel-iyileştirmeli(8) 0.0036 |

## Donanım (kullanıcı): RX 6800 XT, 144 Hz, Intel i9-13xxx
- NVIDIA RTX VSR ve Intel Chrome VSR bayrağı kullanılamaz → kendi WebGPU gölgelendirici hattı (EASU/RCAS tipi yükseltme + ara değerleme).
- Bütçe: kullanıcı ≈%5 GPU yükünü kabul ediyor. Gerçek maliyet ölçülmedi.

## Yeni yetenekler
- `zephyr-lifecycle::restore`: 20 sekme birden yüklenmez; öndeki + öncelikli birkaçı sıralı, kalanı yer tutucu.
- `zephyr-loadpolicy::SiteTrials`: erteleme siteye özel denenir; hata artarsa ya da kazanç <%10 ise o site için kapanır; kullanıcı "bozuldu" derse anında kapanır.
- `cdpprobe --media-cost`: görünür/gizli aşamada CPU + GPU motor (video çözme dahil) kullanımı.

## Medya maliyeti (Kick 1080p, Chrome 158, RX 6800 XT, 19 süreçli deneme profili)
| | Görünür | Gizli (başka sekme öne alındı) |
|---|---|---|
| CPU (tüm süreçler, tek çekirdek %) | 62,4 | 9,4 |
| GPU 3D | %7,0 | %0,1 |
| GPU video motoru ("video codec 0") | %18,9 | %12,5 (görünürdekinin %66'sı) |
Not: gizli aşamada öne alınan YouTube sekmesinin maliyeti de dahildir. Chrome gizliyken CPU'yu zaten ~%85 düşürüyor;
video motoru ise sürüyor. "Yalnızca ses" modunun kazancı en çok bu %12,5'lik video motoru payıdır (site oynatıcısına
özgü uygulama gerekir). Asıl büyük kalem görünür sekmenin CPU'su (%62).

## YouTube hover önizleme (ölçüm)
`ytd-video-preview` (552x311) → `div.ytdVideoPreviewLoaderVideoPreviewContainer` (position:absolute, `position-anchor`, kapsayıcı 576x335)
→ `ytd-video-preview-loader` → `div#video-preview`. Boyut `--ytd-video-preview-width/height` değişkenleriyle satır içi veriliyor.

## Medya maliyeti, 2. ölçüm (Kick 720p, 19 süreç)
| | Görünür | Gizli (YouTube öne alındı) |
|---|---|---|
| Toplam CPU | %41,8 | %25,6 |
| gpu-process | %20,5 | %4,7 |
| Kick renderer | %16,5 | %7,0 |
| GPU video motoru | %11,0 | %6,9 |
Maliyet yayına/çözünürlüğe göre değişiyor (1. ölçüm 1080p: %62). Görünürken yükün yarısı gpu-process.
Sıradaki deney: monitör 60 Hz → gpu-process düşüyor mu (yenileme hızı mı, video/sohbet mi?).

## Ayarlanabilir YouTube önizleme
`[youtube] preview_scale = 1.3` (1.0–2.5). Modül CSS'i `{{preview_scale}}` şablonludur; `pack::render_all` ile doldurulur,
çözülemeyen yer tutucu varsa modül boş enjekte edilir (bozuk CSS yok).

## YouTube önizleme: köşeden boyutlandırma
Ölçüm (1.6x): 552x311 → 884x497. Sağdaki küçük resimlerde önizleme ekrandan 142 px taşıyor → `shiftIntoViewport` ile içeri alınır.
Modül `youtube-preview-zoom`: dört köşe tutamacı, karşı köşe sabit, oran korunur, 1.0–3.0, boyut localStorage'da, çift tık = varsayılan.
Geometri node ile testli; fare etkileşimi canlı denenmedi.
Canlı deneme: `cdpprobe --watch-element "ytd-video-preview" --tab youtube --module youtube-preview-zoom --scale 1.4`

## Video netleştirme (modül `video-enhance`, varsayılan KAPALI)
WebGPU: Catmull-Rom yükseltme → CAS. Kare başına 21 doku okuması/çıkış pikseli; 2560x1440 @60 fps ≈ 4,6 milyar okuma/sn
(aritmetik tahmin, GPU'da ölçülmedi). Shader'lar naga ile doğrulandı; GPU'da çalışması denenmedi.
Gerçek detay eklemez, bitrate artırmaz, DRM'li içerikte çalışmaz. Ekran 2560x1440 ise hedef 4K değil ekran çözünürlüğüdür.
Deneme: `cdpprobe --run-module video-enhance --tab kick --seconds 30 --sharp 0.5` (Alt+E: karşılaştırma).

## YouTube önizleme (canlı sonuç)
Sürükleyerek boyutlandırma çalıştı (ölçek 1,07→2,64; sabit köşe kaymadı, translate telafisi tuttu).
Düzeltmeler: tutamaçlar yalnızca üzerine gelince görünür (36 px görünmez tutma alanı), sağ tık = varsayılan,
çift dokunuş pointerup'ta algılanır (dblclick olayına bağlı değil).

## Kabuk kararı (kullanıcı): önce WebView2, performans/görsel destek yetmezse CEF
WebView2: TrySuspend, IsDocumentPlayingAudio, MemoryUsageTargetLevel, CallDevToolsProtocolMethod, WebResourceRequested,
AddScriptToExecuteOnDocumentCreated mevcut. DRM ve süreç düzeyi denetimi doğrulanmadı.

## Video netleştirme: ilk canlı sonuç (Kick, Chrome 158, RX 6800 XT)
`state: running`, hata yok. 30 sn'de 1773 kare (~59 fps), 1920x1080 → 2220x1249. Kare başına CPU gönderme süresi 0,24 ms
(≈ çekirdeğin %1,4'ü @60 fps). GPU maliyeti henüz ölçülmedi: A/B için Alt+E ile aç/kapat, her ikisinde `--media-cost`.

## YouTube önizleme: 2. tur düzeltme (kullanıcı geri bildirimi)
Sorunlar: nokta video köşesinde değil (kapsayıcı köşesine konmuştu; video 12*ölçek px içerideydi), kenar fareyi izlemiyor
(kapsayıcı köşesine göre hesap + tıklama ofseti + köşegen izdüşümü), bırakınca önizleme kapanıyor (fare dışarıda kalıyor olabilir).
Çözüm: tüm geometri videonun (ytd-video-preview) köşelerine göre; transform-origin = videonun sabit köşesi; tıklama ofseti korunur;
baskın eksen ölçeği; köşe işareti = yuvarlatılmış L; sürükleme + 400 ms boyunca leave olayları engellenir.

## Netleştirme maliyeti ölçümü (Kick 1080p, görünür aşama, `3d` GPU motoru)
Modülsüz: %7,0 · %6,2 · %7,1 · %6,9 (4 ölçüm). Modül açık (eski 16-tap harici doku tasarımı): %16,4 · %15,8 → ≈ +9 puan.
Bütçe (%5) aşıldı. 2. koşuda Alt+E basılmamış görünüyor (3d aynı), yani gerçek A/B yok; ölçümler oturumlar arası.
Kök neden tahmini: her okumada YUV→RGB yapan 16 harici doku okuması (44M/kare).
Yeni tasarım: kopya (2M harici okuma) → Catmull-Rom 9 bilineer okuma → CAS. 9-tap, 16-tap referansla ≤1e-4 uyumlu (testli).
Beklenti: 3-4x daha ucuz (ÖLÇÜLMEDİ). Gizliyken modül durur: `3d` %0,2–1,8.

## Kabuk: WebView2 çalışma zamanı kurulu (158.0.4370.61)
