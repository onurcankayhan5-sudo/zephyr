//! Shader'lari naga ile (WebGPU'nun WGSL derleyicisine yakin) ayristirip doğrular: sozdizimi + tip denetimi.
use zephyr_adblock::pack::{builtin, settings};

fn extract(js: &str, marker: &str) -> String {
    let at = js.find(marker).unwrap_or_else(|| panic!("isaret yok: {marker}"));
    let rest = &js[at + marker.len()..];
    let a = rest.find('`').unwrap() + 1;
    let b = rest[a..].find('`').unwrap();
    rest[a..a + b].to_string()
}

fn validate(src: &str, label: &str) {
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{label}: ayrıştırma hatası:\n{}", e.emit_to_string(src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{label}: doğrulama hatası: {e:?}"));
    let names: Vec<_> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"vs") && names.contains(&"fs"), "{label}: {names:?}");
}

#[test]
fn enhance_shaders_parse_and_validate() {
    let js = &builtin().modules.iter().find(|m| m.id == "video-enhance").unwrap().render(&settings(1.3, 0.5)).js;
    assert!(!js.is_empty());
    validate(&extract(js, "/* wgsl-copy */"), "copy");
    validate(&extract(js, "/* wgsl-up */"), "upscale");
    validate(&extract(js, "/* wgsl-cas */"), "cas");
}

#[test]
fn enhance_module_is_safe_without_webgpu() {
    if std::process::Command::new("node").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        return;
    }
    let js = builtin().modules.iter().find(|m| m.id == "video-enhance").unwrap().render(&settings(1.3, 0.7)).js;
    assert!(js.contains("var SHARP = 0.70;"));
    let harness = format!(
        r#"
global.window=global; global.navigator={{}}; global.document={{}};
{js}
if(window.__zephyrEnhance.state!=='unsupported'){{console.error('beklenen: unsupported, gelen: '+window.__zephyrEnhance.state);process.exit(1)}}
"#
    );
    let p = std::env::temp_dir().join("zephyr_enh_test.js");
    std::fs::write(&p, harness).unwrap();
    let out = std::process::Command::new("node").arg(&p).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
