//! Uçtan uca şifreli hesap/senkronizasyon çekirdeği.
//!  * Sunucu yalnızca şifreli kayıt görür (içerik, şifre, kart, site listesi okunamaz).
//!  * Giriş: e-postaya gelen tek kullanımlık kod (parola sunucuya hiç gitmez).
//!  * Veri anahtarı (DEK) rastgeledir; ana parola ve kurtarma anahtarı onu ayrı ayrı sarar.
//!    Parola değişince veri yeniden şifrelenmez, yalnızca sarmalayıcı değişir.
pub mod auth;
pub mod records;
pub mod vault;
