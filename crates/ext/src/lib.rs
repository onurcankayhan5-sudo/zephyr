//! Eklenti ana bilgisayarı: wasmi (yorumlayıcı) ile kum havuzu.
//! Neden wasmi? JIT yok → derleyici bellek/başlangıç maliyeti yok, küçük ayak izi; eklentiler
//! küçük mantık parçaları olduğu için yorumlayıcı hızı yeterli. Ağır hesap gerekirse wasmtime
//! `Runtime` arayüzü arkasında eklenebilir.
//!  * CPU: yakıt (fuel) ölçümü ve çağrı başına üst sınır
//!  * Bellek: StoreLimits ile sert üst sınır
//!  * Ağ/izin: yalnızca bildirilen ana makineler, dakika kotası
//!  * Governor: öndeki sekmeye zarar veren eklentiyi otomatik kısar/askıya alır
use std::collections::HashMap;
use wasmi::{Caller, Config, Engine, Instance, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

#[derive(Clone, Debug, Default)]
pub struct Permissions {
    pub hosts: Vec<String>,
    pub max_net_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Limits {
    pub fuel_per_call: u64,
    pub max_memory_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self { fuel_per_call: 5_000_000, max_memory_bytes: 8 * 1024 * 1024 }
    }
}

#[derive(Default)]
struct HostState {
    limits: Option<StoreLimits>,
    perms: Permissions,
    log: Vec<String>,
    net_bytes: u64,
    denied: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CostCard {
    pub calls: u64,
    pub fuel_used: u64,
    pub peak_memory: u64,
    pub net_bytes: u64,
    pub denied_calls: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExtError {
    OutOfFuel,
    Trap(String),
    Load(String),
    NoSuchExport,
}

pub struct Extension {
    pub id: String,
    store: Store<HostState>,
    instance: Instance,
    fuel_per_call: u64,
    card: CostCard,
}

fn read_str(caller: &Caller<'_, HostState>, ptr: i32, len: i32) -> Option<String> {
    if !(0..=4096).contains(&len) || ptr < 0 {
        return None;
    }
    let mem = caller.get_export("mem")?.into_memory()?;
    let mut buf = vec![0u8; len as usize];
    mem.read(caller, ptr as usize, &mut buf).ok()?;
    String::from_utf8(buf).ok()
}

impl Extension {
    pub fn load(id: &str, wasm: &[u8], perms: Permissions, limits: Limits) -> Result<Self, ExtError> {
        let mut cfg = Config::default();
        cfg.consume_fuel(true);
        let engine = Engine::new(&cfg);
        let module = Module::new(&engine, wasm).map_err(|e| ExtError::Load(e.to_string()))?;
        let mut linker = <Linker<HostState>>::new(&engine);
        linker
            .func_wrap("zephyr", "log", |caller: Caller<'_, HostState>, ptr: i32, len: i32| {
                if let Some(s) = read_str(&caller, ptr, len) {
                    let mut caller = caller;
                    let st = caller.data_mut();
                    if st.log.len() < 100 {
                        st.log.push(s);
                    }
                }
            })
            .map_err(|e| ExtError::Load(e.to_string()))?;
        // net_fetch(host_ptr, host_len, bytes) -> 0 tamam, -1 izin yok, -2 kota aşıldı
        linker
            .func_wrap("zephyr", "net_fetch", |caller: Caller<'_, HostState>, ptr: i32, len: i32, bytes: i32| -> i32 {
                let host = read_str(&caller, ptr, len);
                let mut caller = caller;
                let st = caller.data_mut();
                let Some(host) = host else { st.denied += 1; return -1 };
                let ok = st.perms.hosts.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")));
                if !ok {
                    st.denied += 1;
                    return -1;
                }
                let b = bytes.max(0) as u64;
                if st.net_bytes + b > st.perms.max_net_bytes {
                    st.denied += 1;
                    return -2;
                }
                st.net_bytes += b;
                0
            })
            .map_err(|e| ExtError::Load(e.to_string()))?;
        let state = HostState {
            limits: Some(StoreLimitsBuilder::new().memory_size(limits.max_memory_bytes).build()),
            perms,
            ..Default::default()
        };
        let mut store = Store::new(&engine, state);
        store.limiter(|s| s.limits.as_mut().unwrap());
        store.set_fuel(limits.fuel_per_call).map_err(|e| ExtError::Load(e.to_string()))?;
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| ExtError::Load(e.to_string()))?;
        Ok(Self { id: id.to_string(), store, instance, fuel_per_call: limits.fuel_per_call, card: CostCard::default() })
    }

    /// `fuel_scale`: governor'ın verdiği kısma çarpanı (1.0 = normal).
    pub fn call(&mut self, name: &str, arg: i32, fuel_scale: f32) -> Result<i32, ExtError> {
        let f = self
            .instance
            .get_typed_func::<i32, i32>(&self.store, name)
            .map_err(|_| ExtError::NoSuchExport)?;
        let budget = ((self.fuel_per_call as f32) * fuel_scale.clamp(0.0, 1.0)) as u64;
        self.store.set_fuel(budget).map_err(|e| ExtError::Trap(e.to_string()))?;
        let res = f.call(&mut self.store, arg);
        let left = self.store.get_fuel().unwrap_or(0);
        self.card.fuel_used += budget.saturating_sub(left);
        self.card.calls += 1;
        if let Some(mem) = self.instance.get_memory(&self.store, "mem") {
            self.card.peak_memory = self.card.peak_memory.max(mem.data_size(&self.store) as u64);
        }
        match res {
            Ok(v) => Ok(v),
            Err(e) if matches!(e.as_trap_code(), Some(wasmi::TrapCode::OutOfFuel)) => Err(ExtError::OutOfFuel),
            Err(e) => Err(ExtError::Trap(e.to_string())),
        }
    }

    pub fn card(&self) -> CostCard {
        let st = self.store.data();
        CostCard { net_bytes: st.net_bytes, denied_calls: st.denied, ..self.card.clone() }
    }
    pub fn logs(&self) -> &[String] {
        &self.store.data().log
    }
}

// ---------------------------------------------------------------- Governor

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Throttle {
    None = 0,
    Half = 1,
    Quarter = 2,
    Suspended = 3,
}
impl Throttle {
    pub fn fuel_scale(self) -> f32 {
        match self {
            Throttle::None => 1.0,
            Throttle::Half => 0.5,
            Throttle::Quarter => 0.25,
            Throttle::Suspended => 0.0,
        }
    }
    fn up(self) -> Self {
        match self {
            Throttle::None => Throttle::Half,
            Throttle::Half => Throttle::Quarter,
            _ => Throttle::Suspended,
        }
    }
    fn down(self) -> Self {
        match self {
            Throttle::Suspended => Throttle::Quarter,
            Throttle::Quarter => Throttle::Half,
            _ => Throttle::None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GovernorCfg {
    /// Ön plan karesi bu kadar ms'yi aşarsa "zarar" sayılır.
    pub jank_ms: f32,
    pub escalate_cooldown_ms: u64,
    /// Bu kadar süre rahat geçerse kısıtlar gevşer.
    pub calm_ms: u64,
}
impl Default for GovernorCfg {
    fn default() -> Self {
        Self { jank_ms: 12.0, escalate_cooldown_ms: 2_000, calm_ms: 10_000 }
    }
}

pub struct Governor {
    cfg: GovernorCfg,
    levels: HashMap<String, Throttle>,
    last_escalation: Option<u64>,
    calm_since: Option<u64>,
}

impl Governor {
    pub fn new(cfg: GovernorCfg) -> Self {
        Self { cfg, levels: HashMap::new(), last_escalation: None, calm_since: None }
    }
    pub fn level(&self, id: &str) -> Throttle {
        self.levels.get(id).copied().unwrap_or(Throttle::None)
    }

    /// `cpu_cost`: son pencerede eklenti başına harcanan yakıt. `fg_frame_ms`: ön plan en uzun kare süresi.
    pub fn tick(&mut self, now: u64, cpu_cost: &HashMap<String, u64>, fg_frame_ms: f32, mem_pressure: bool) {
        let hurting = fg_frame_ms > self.cfg.jank_ms || mem_pressure;
        if hurting {
            self.calm_since = None;
            if self.last_escalation.map(|t| now.saturating_sub(t) >= self.cfg.escalate_cooldown_ms).unwrap_or(true) {
                // En pahalı, henüz askıda olmayan eklentiyi kıs.
                let mut ids: Vec<(&String, &u64)> = cpu_cost
                    .iter()
                    .filter(|(id, c)| **c > 0 && self.level(id) != Throttle::Suspended)
                    .collect();
                ids.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
                if let Some((id, _)) = ids.first() {
                    let next = self.level(id).up();
                    self.levels.insert((*id).clone(), next);
                    self.last_escalation = Some(now);
                }
            }
        } else {
            let since = *self.calm_since.get_or_insert(now);
            if now.saturating_sub(since) >= self.cfg.calm_ms {
                for l in self.levels.values_mut() {
                    *l = l.down();
                }
                self.levels.retain(|_, l| *l != Throttle::None);
                self.calm_since = Some(now);
            }
        }
    }
}

// ------------------------------------------------------------ tembel yükleme

/// Eklentiler yalnızca eşleşen sitede yüklenir; boşta kalanlar bellekten atılır.
#[derive(Default)]
pub struct LazySet {
    last_used: HashMap<String, u64>,
}
impl LazySet {
    pub fn touch(&mut self, id: &str, now: u64) {
        self.last_used.insert(id.to_string(), now);
    }
    pub fn is_loaded(&self, id: &str) -> bool {
        self.last_used.contains_key(id)
    }
    /// Boşta kalanları listeden çıkarır ve döndürür (çağıran `Extension`'ı düşürür).
    pub fn evict_idle(&mut self, now: u64, idle_ms: u64) -> Vec<String> {
        let mut gone: Vec<String> = self
            .last_used
            .iter()
            .filter(|(_, t)| now.saturating_sub(**t) >= idle_ms)
            .map(|(k, _)| k.clone())
            .collect();
        gone.sort();
        for g in &gone {
            self.last_used.remove(g);
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wasm(wat_src: &str) -> Vec<u8> {
        wat::parse_str(wat_src).unwrap()
    }
    fn perms() -> Permissions {
        Permissions { hosts: vec!["example.com".into()], max_net_bytes: 1000 }
    }

    #[test]
    fn simple_call_and_cost_card() {
        let w = wasm(r#"(module (func (export "add1") (param i32) (result i32) local.get 0 i32.const 1 i32.add))"#);
        let mut e = Extension::load("t", &w, perms(), Limits::default()).unwrap();
        assert_eq!(e.call("add1", 41, 1.0), Ok(42));
        let c = e.card();
        assert_eq!(c.calls, 1);
        assert!(c.fuel_used > 0 && c.fuel_used < 100);
    }

    #[test]
    fn infinite_loop_runs_out_of_fuel() {
        let w = wasm(r#"(module (func (export "spin") (param i32) (result i32) (loop $l (br $l)) i32.const 0))"#);
        let mut e = Extension::load("t", &w, perms(), Limits { fuel_per_call: 10_000, ..Default::default() }).unwrap();
        assert_eq!(e.call("spin", 0, 1.0), Err(ExtError::OutOfFuel));
        assert!(e.card().fuel_used >= 9_000);
    }

    #[test]
    fn throttle_scales_fuel() {
        let w = wasm(r#"(module (func (export "spin") (param i32) (result i32) (loop $l (br $l)) i32.const 0))"#);
        let mut e = Extension::load("t", &w, perms(), Limits { fuel_per_call: 10_000, ..Default::default() }).unwrap();
        let _ = e.call("spin", 0, 0.25);
        assert!(e.card().fuel_used <= 2_600);
    }

    #[test]
    fn memory_growth_is_capped() {
        let w = wasm(r#"(module (memory (export "mem") 1) (func (export "grow") (param i32) (result i32) local.get 0 memory.grow))"#);
        let mut e = Extension::load("t", &w, perms(), Limits { max_memory_bytes: 3 * 65536, ..Default::default() }).unwrap();
        assert_eq!(e.call("grow", 1, 1.0), Ok(1)); // 1 → 2 sayfa
        assert_eq!(e.call("grow", 50, 1.0), Ok(-1)); // sınırı aşıyor → reddedildi
    }

    const NET: &str = r#"(module
        (import "zephyr" "net_fetch" (func $f (param i32 i32 i32) (result i32)))
        (import "zephyr" "log" (func $log (param i32 i32)))
        (memory (export "mem") 1)
        (data (i32.const 0) "example.comevil.com")
        (func (export "good") (param i32) (result i32) i32.const 0 i32.const 11 local.get 0 call $f)
        (func (export "bad") (param i32) (result i32) i32.const 11 i32.const 8 local.get 0 call $f)
        (func (export "hello") (param i32) (result i32) i32.const 0 i32.const 11 call $log i32.const 0))"#;

    #[test]
    fn network_permission_and_quota() {
        let mut e = Extension::load("t", &wasm(NET), perms(), Limits::default()).unwrap();
        assert_eq!(e.call("good", 600, 1.0), Ok(0));
        assert_eq!(e.call("good", 600, 1.0), Ok(-2)); // 1000 B kotası aşıldı
        assert_eq!(e.call("bad", 1, 1.0), Ok(-1)); // izinsiz ana makine
        let c = e.card();
        assert_eq!((c.net_bytes, c.denied_calls), (600, 2));
    }

    #[test]
    fn host_log_works() {
        let mut e = Extension::load("t", &wasm(NET), perms(), Limits::default()).unwrap();
        e.call("hello", 0, 1.0).unwrap();
        assert_eq!(e.logs(), ["example.com"]);
    }

    #[test]
    fn missing_export_and_bad_module() {
        let w = wasm(r#"(module (func (export "a") (param i32) (result i32) local.get 0))"#);
        let mut e = Extension::load("t", &w, perms(), Limits::default()).unwrap();
        assert_eq!(e.call("nope", 0, 1.0), Err(ExtError::NoSuchExport));
        assert!(matches!(Extension::load("t", b"junk", perms(), Limits::default()), Err(ExtError::Load(_))));
    }

    #[test]
    fn governor_throttles_costliest_when_foreground_janks_and_recovers() {
        let mut g = Governor::new(GovernorCfg::default());
        let cost: HashMap<String, u64> = [("a".to_string(), 100), ("b".to_string(), 900)].into();
        g.tick(0, &cost, 30.0, false);
        assert_eq!((g.level("b"), g.level("a")), (Throttle::Half, Throttle::None));
        g.tick(500, &cost, 30.0, false); // bekleme süresi dolmadı
        assert_eq!(g.level("b"), Throttle::Half);
        g.tick(2_000, &cost, 30.0, false);
        g.tick(4_000, &cost, 30.0, false);
        assert_eq!(g.level("b"), Throttle::Suspended);
        g.tick(6_000, &cost, 30.0, false); // b askıda → sıradaki en pahalı
        assert_eq!(g.level("a"), Throttle::Half);
        // Sakin dönem: kademeli gevşeme
        g.tick(7_000, &cost, 5.0, false);
        g.tick(17_000, &cost, 5.0, false);
        assert_eq!(g.level("b"), Throttle::Quarter);
        g.tick(27_000, &cost, 5.0, false);
        g.tick(37_000, &cost, 5.0, false);
        g.tick(47_000, &cost, 5.0, false);
        assert_eq!((g.level("a"), g.level("b")), (Throttle::None, Throttle::None));
    }

    #[test]
    fn governor_ignores_zero_cost_extensions() {
        let mut g = Governor::new(GovernorCfg::default());
        let cost: HashMap<String, u64> = [("idle".to_string(), 0)].into();
        g.tick(0, &cost, 50.0, true);
        assert_eq!(g.level("idle"), Throttle::None);
    }

    #[test]
    fn lazy_set_evicts_idle() {
        let mut l = LazySet::default();
        l.touch("a", 0);
        l.touch("b", 50_000);
        assert_eq!(l.evict_idle(60_000, 60_000), vec!["a"]);
        assert!(!l.is_loaded("a") && l.is_loaded("b"));
    }
}
