//! Güç/bellek profili. Saf mantık (test edilir) + Windows uygulaması (`windows` modülü).
//!
//! Önemli: bir renderer süreci birden çok sekme barındırabilir (process-per-site).
//! Süreçte tek bir ön plan sekmesi varsa süreç kısılamaz: profil = barındırılan
//! sekmelerin EN YÜKSEK profili. Bu, süreç paylaşımının gizli maliyetidir.
use std::collections::{HashMap, HashSet};
use zephyr_lifecycle::{Mode, Ms, TabId};
use zephyr_memacct::{Pid, Topology};

/// Sıralama önemli: büyük = daha çok kaynak hakkı.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Profile {
    Frozen,
    FrozenWake,
    Background,
    BackgroundMedia,
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemPriority {
    VeryLow,
    Low,
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Actions {
    pub eco_qos: bool,
    pub mem_priority: MemPriority,
    /// Çalışma kümesini boşalt (sayfalar standby/diske gider, geri dönüşte sayfa hatası olur).
    pub trim_after_ms: Option<Ms>,
}

pub fn actions_for(p: Profile) -> Actions {
    match p {
        Profile::Frozen => Actions { eco_qos: true, mem_priority: MemPriority::VeryLow, trim_after_ms: Some(1_500) },
        // Uyanan sekmede zorla küçültme yok (her uyanışta sayfa-giriş fırtınası) ve EcoQoS kapalı
        // (bildirim kontrolü yavaşlamasın).
        Profile::FrozenWake => Actions { eco_qos: false, mem_priority: MemPriority::VeryLow, trim_after_ms: None },
        // ÖLÇÜME DAYALI: oynayan YouTube sekmesinde EcoQoS + düşük bellek önceliği CPU süresini ~3x,
        // sayfa hatasını ~8x artırdı (Chrome renderer, Windows, tek ölçüm). Çalışan JS'li sekmelere
        // yeni ölçüm olmadan dokunulmaz.
        Profile::Background | Profile::BackgroundMedia => {
            Actions { eco_qos: false, mem_priority: MemPriority::Normal, trim_after_ms: None }
        }
        Profile::Normal => Actions { eco_qos: false, mem_priority: MemPriority::Normal, trim_after_ms: None },
    }
}

pub fn profile_for(mode: Mode, has_wake: bool) -> Profile {
    match mode {
        Mode::Foreground | Mode::Pip | Mode::Realtime => Profile::Normal,
        Mode::BackgroundAudio => Profile::BackgroundMedia,
        Mode::Throttled | Mode::Wake => Profile::Background,
        Mode::Frozen | Mode::Discarded => if has_wake { Profile::FrozenWake } else { Profile::Frozen },
    }
}

/// Her süreç için etkin profil = barındırdığı sekmelerin en yükseği. Bilinmeyen sekme → Normal (güvenli taraf).
pub fn resolve_profiles(
    topo: &Topology,
    modes: &HashMap<TabId, Mode>,
    wake_tabs: &HashSet<TabId>,
) -> HashMap<Pid, Profile> {
    let mut out = HashMap::new();
    for (pid, tabs) in &topo.hosts {
        if tabs.is_empty() {
            continue;
        }
        let p = tabs
            .iter()
            .map(|t| match modes.get(t) {
                Some(m) => profile_for(*m, wake_tabs.contains(t)),
                None => Profile::Normal,
            })
            .max()
            .unwrap();
        out.insert(*pid, p);
    }
    out
}

pub trait PowerControl {
    fn apply(&mut self, pid: Pid, a: &Actions) -> Result<(), String>;
    fn trim(&mut self, pid: Pid) -> Result<(), String>;
}

struct Applied {
    profile: Profile,
    since: Ms,
    trimmed: bool,
}

/// Yalnızca DEĞİŞEN süreçlere dokunur; kısma gecikmeli ve tek seferliktir.
pub struct Governor<P: PowerControl> {
    ctl: P,
    applied: HashMap<Pid, Applied>,
}

impl<P: PowerControl> Governor<P> {
    pub fn new(ctl: P) -> Self {
        Self { ctl, applied: HashMap::new() }
    }
    pub fn control(&self) -> &P {
        &self.ctl
    }
    pub fn tick(&mut self, now: Ms, desired: &HashMap<Pid, Profile>) -> Vec<String> {
        let mut errors = Vec::new();
        self.applied.retain(|pid, _| desired.contains_key(pid));
        let mut pids: Vec<&Pid> = desired.keys().collect();
        pids.sort_unstable();
        for pid in pids {
            let want = desired[pid];
            let a = actions_for(want);
            let changed = self.applied.get(pid).map(|x| x.profile != want).unwrap_or(true);
            if changed {
                match self.ctl.apply(*pid, &a) {
                    Ok(()) => {
                        self.applied.insert(*pid, Applied { profile: want, since: now, trimmed: false });
                    }
                    Err(e) => errors.push(format!("pid {pid}: {e}")),
                }
            }
            if let (Some(st), Some(delay)) = (self.applied.get_mut(pid), a.trim_after_ms) {
                if !st.trimmed && now.saturating_sub(st.since) >= delay {
                    match self.ctl.trim(*pid) {
                        Ok(()) => st.trimmed = true,
                        Err(e) => errors.push(format!("pid {pid} trim: {e}")),
                    }
                }
            }
        }
        errors
    }
}

#[cfg(windows)]
pub mod windows {
    //! Windows uygulaması. NOT: Bu modül Linux'ta derlenemez; API adları windows-sys 0.61 kaynağıyla
    //! doğrulandı ama Windows'ta derleyip denemek gerekir.
    use super::{Actions, MemPriority, PowerControl};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::ProcessStatus::{
        K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, ProcessMemoryPriority, ProcessPowerThrottling, SetProcessInformation,
        MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW, MEMORY_PRIORITY_NORMAL, MEMORY_PRIORITY_VERY_LOW,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
        PROCESS_SET_QUOTA,
    };

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
    fn open(pid: u32, access: u32) -> Result<Handle, String> {
        let h = unsafe { OpenProcess(access, 0, pid) };
        if h.is_null() { Err(format!("OpenProcess({pid}) başarısız")) } else { Ok(Handle(h)) }
    }

    pub struct WindowsPower;
    impl PowerControl for WindowsPower {
        fn apply(&mut self, pid: u32, a: &Actions) -> Result<(), String> {
            let h = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
            let st = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: if a.eco_qos { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
            };
            let ok1 = unsafe {
                SetProcessInformation(
                    h.0,
                    ProcessPowerThrottling,
                    &st as *const _ as *const core::ffi::c_void,
                    core::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                )
            };
            let mp = MEMORY_PRIORITY_INFORMATION {
                MemoryPriority: match a.mem_priority {
                    MemPriority::VeryLow => MEMORY_PRIORITY_VERY_LOW,
                    MemPriority::Low => MEMORY_PRIORITY_LOW,
                    MemPriority::Normal => MEMORY_PRIORITY_NORMAL,
                },
            };
            let ok2 = unsafe {
                SetProcessInformation(
                    h.0,
                    ProcessMemoryPriority,
                    &mp as *const _ as *const core::ffi::c_void,
                    core::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
                )
            };
            if ok1 == 0 || ok2 == 0 {
                return Err(format!("SetProcessInformation eco={} mem={}", ok1 != 0, ok2 != 0));
            }
            Ok(())
        }

        fn trim(&mut self, pid: u32) -> Result<(), String> {
            let h = open(pid, PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION)?;
            if unsafe { K32EmptyWorkingSet(h.0) } == 0 {
                return Err("EmptyWorkingSet başarısız".into());
            }
            Ok(())
        }
    }



    /// (toplam fiziksel RAM, kullanılabilir fiziksel RAM) bayt. "Kullanılabilir" = boş + standby.
    pub fn system_memory() -> Result<(u64, u64), String> {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = unsafe { core::mem::zeroed() };
        m.dwLength = core::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
            return Err("GlobalMemoryStatusEx başarısız".into());
        }
        Ok((m.ullTotalPhys, m.ullAvailPhys))
    }


    /// Sürecin toplam işlemci süresi (çekirdek + kullanıcı), ms.
    pub fn cpu_time_ms(pid: u32) -> Result<u64, String> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetProcessTimes;
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        if unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) } == 0 {
            return Err("GetProcessTimes başarısız".into());
        }
        let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        Ok((ft(k) + ft(u)) / 10_000) // 100 ns birimi → ms
    }

    /// Bir sürecin bellek ölçümü (deneme programı için).
    #[derive(Clone, Copy, Debug)]
    pub struct ProcMem {
        pub private_ws: u64,
        pub working_set: u64,
        pub page_faults: u32,
    }

    pub fn query(pid: u32) -> Result<ProcMem, String> {
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut c: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { core::mem::zeroed() };
        c.cb = core::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let ok = unsafe { K32GetProcessMemoryInfo(h.0, &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
        if ok == 0 {
            return Err("GetProcessMemoryInfo başarısız".into());
        }
        Ok(ProcMem {
            private_ws: c.PrivateWorkingSetSize as u64,
            working_set: c.WorkingSetSize as u64,
            page_faults: c.PageFaultCount,
        })
    }

    /// Özel çalışma belleği (PrivateWorkingSetSize), Windows 10 1809+.
    pub struct WindowsSampler;
    impl zephyr_memacct::MemorySampler for WindowsSampler {
        fn private_bytes(&self, pid: u32) -> Option<u64> {
            let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
            let mut c: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { core::mem::zeroed() };
            c.cb = core::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            let ok = unsafe {
                K32GetProcessMemoryInfo(h.0, &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb)
            };
            (ok != 0).then(|| c.PrivateWorkingSetSize as u64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        applied: Vec<(Pid, Actions)>,
        trimmed: Vec<Pid>,
    }
    impl PowerControl for Fake {
        fn apply(&mut self, pid: Pid, a: &Actions) -> Result<(), String> {
            self.applied.push((pid, *a));
            Ok(())
        }
        fn trim(&mut self, pid: Pid) -> Result<(), String> {
            self.trimmed.push(pid);
            Ok(())
        }
    }

    fn topo() -> Topology {
        let mut t = Topology::default();
        t.hosts.insert(10, vec![1]);
        t.hosts.insert(11, vec![2, 3]); // aynı site, iki sekme
        t
    }

    #[test]
    fn mapping() {
        assert_eq!(profile_for(Mode::Foreground, false), Profile::Normal);
        assert_eq!(profile_for(Mode::BackgroundAudio, false), Profile::BackgroundMedia);
        assert_eq!(profile_for(Mode::Frozen, false), Profile::Frozen);
        assert_eq!(profile_for(Mode::Frozen, true), Profile::FrozenWake);
        assert!(Profile::Frozen < Profile::Background && Profile::Background < Profile::Normal);
    }

    #[test]
    fn shared_process_cannot_be_throttled_while_one_tab_is_foreground() {
        let modes: HashMap<_, _> = [(1, Mode::Frozen), (2, Mode::Foreground), (3, Mode::Frozen)].into();
        let r = resolve_profiles(&topo(), &modes, &HashSet::new());
        assert_eq!(r[&10], Profile::Frozen);
        assert_eq!(r[&11], Profile::Normal);
        let modes: HashMap<_, _> = [(1, Mode::Frozen), (2, Mode::Frozen), (3, Mode::Frozen)].into();
        assert_eq!(resolve_profiles(&topo(), &modes, &HashSet::new())[&11], Profile::Frozen);
    }

    #[test]
    fn unknown_tab_is_safe_normal() {
        let modes: HashMap<_, _> = [(1, Mode::Frozen)].into();
        assert_eq!(resolve_profiles(&topo(), &modes, &HashSet::new())[&11], Profile::Normal);
    }

    #[test]
    fn governor_applies_only_on_change_and_trims_once_after_delay() {
        let mut g = Governor::new(Fake::default());
        let d: HashMap<_, _> = [(10, Profile::Frozen)].into();
        g.tick(0, &d);
        g.tick(500, &d);
        assert_eq!(g.control().applied.len(), 1);
        assert!(g.control().trimmed.is_empty());
        g.tick(1_600, &d);
        g.tick(5_000, &d);
        assert_eq!(g.control().trimmed, vec![10]);
        assert_eq!(g.control().applied.len(), 1);
        // Geri dönüş: ön plan → eco kapanır, tekrar trim yok.
        let d2: HashMap<_, _> = [(10, Profile::Normal)].into();
        g.tick(6_000, &d2);
        let (_, a) = g.control().applied.last().unwrap();
        assert!(!a.eco_qos && a.mem_priority == MemPriority::Normal);
        assert_eq!(g.control().trimmed.len(), 1);
    }

    #[test]
    fn wake_tabs_never_force_trimmed() {
        let mut g = Governor::new(Fake::default());
        let d: HashMap<_, _> = [(10, Profile::FrozenWake)].into();
        g.tick(0, &d);
        g.tick(60_000, &d);
        assert!(g.control().trimmed.is_empty());
        assert_eq!(g.control().applied[0].1.mem_priority, MemPriority::VeryLow);
    }

    #[test]
    fn running_tabs_are_left_alone() {
        for p in [Profile::Normal, Profile::Background, Profile::BackgroundMedia] {
            let a = actions_for(p);
            assert!(!a.eco_qos && a.mem_priority == MemPriority::Normal && a.trim_after_ms.is_none(), "{p:?}");
        }
    }

    #[test]
    fn only_frozen_tabs_are_squeezed() {
        let f = actions_for(Profile::Frozen);
        assert!(f.eco_qos && f.mem_priority == MemPriority::VeryLow && f.trim_after_ms.is_some());
        let w = actions_for(Profile::FrozenWake);
        assert!(!w.eco_qos && w.mem_priority == MemPriority::VeryLow && w.trim_after_ms.is_none());
    }
}
