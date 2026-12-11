use std::process::Command;
use zephyr_adblock::pack::{builtin, settings_with_preview_scale};

#[test]
fn preview_resize_geometry_and_safe_load() {
    if Command::new("node").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        return;
    }
    let pack = builtin();
    let m = pack.modules.iter().find(|m| m.id == "youtube-preview-zoom").unwrap();
    let js = m.render(&settings_with_preview_scale(1.3)).js;
    let harness = format!(
        r#"
const el=()=>({{style:{{setProperty(){{}}}},setAttribute(){{}},appendChild(){{}},addEventListener(){{}},classList:{{contains:()=>false}}}});
global.window=global; global.innerWidth=2545; global.innerHeight=1300;
global.document={{querySelector:()=>null,getElementById:()=>null,createElement:el,head:el(),documentElement:el()}};
global.localStorage={{getItem:()=>null,setItem(){{}}}};
global.setInterval=()=>0; global.addEventListener=()=>{{}}; global.MutationObserver=class{{observe(){{}} disconnect(){{}}}};
{js}
const g=window.__zephyrYtPreview, fails=[], near=(a,b)=>Math.abs(a-b)<1e-6;
// 1) kosegen izdusumu
if(!near(g.projectScale({{x:0,y:0}},{{x:100,y:100}},{{x:200,y:200}},1,1,3),2)) fails.push('project 2x');
if(!near(g.projectScale({{x:0,y:0}},{{x:100,y:100}},{{x:50,y:50}},1,1,3),1)) fails.push('alt sinir');
if(!near(g.projectScale({{x:0,y:0}},{{x:100,y:100}},{{x:900,y:900}},1,1,3),3)) fails.push('ust sinir');
if(!near(g.projectScale({{x:0,y:0}},{{x:100,y:100}},{{x:200,y:0}},1,1,3),1)) fails.push('kosegen disi');
// 2) tutulan kose ekrana sigsin
const s=g.limitToViewport({{x:100,y:100}},{{x:300,y:200}},3,1,500,400,8);
if(!near(s,1.96)) fails.push('limit '+s);
const n=g.limitToViewport({{x:500,y:300}},{{x:200,y:100}},2,1,600,400,8);   // sol-ust yone buyume
if(!(n>1 && n<2)) fails.push('limit sol-ust '+n);
// 3) kullanicinin olctugu tasma: x=1803..2687, ekran 2545
const d=g.shiftIntoViewport({{left:1803,right:2687,top:43,bottom:540,width:884,height:497}},2545,1300,8);
if(!(near(d.dx,-150)&&near(d.dy,0))) fails.push('shift '+JSON.stringify(d));
const d2=g.shiftIntoViewport({{left:-40,right:500,top:-5,bottom:300,width:540,height:305}},2545,1300,8);
if(!(near(d2.dx,48)&&near(d2.dy,13))) fails.push('shift2 '+JSON.stringify(d2));
// 3b) baskin eksen: fare hangi yonde cok hareket ettiyse o kenar fareye yapisir
if(!near(g.axisScale({{x:0,y:0}},{{x:100,y:60}},{{x:150,y:70}},1,1,3),1.5)) fails.push('axis x');
if(!near(g.axisScale({{x:0,y:0}},{{x:100,y:60}},{{x:110,y:120}},1,1,3),2)) fails.push('axis y');
if(!near(g.axisScale({{x:0,y:0}},{{x:100,y:60}},{{x:900,y:900}},1,1,3),3)) fails.push('axis ust');
if(!near(g.axisScale({{x:0,y:0}},{{x:100,y:60}},{{x:10,y:10}},2,1,3),1)) fails.push('axis alt');
// sol-ust kosesi tutulurken (karsi kose sag-alt)
if(!near(g.axisScale({{x:500,y:300}},{{x:400,y:240}},{{x:300,y:260}},1,1,3),2)) fails.push('axis ters yon');
// 4) cift dokunus
if(!g.isDoubleTap({{t:100,x:10,y:10}},{{t:400,x:12,y:11}},450,14)) fails.push('cift dokunus');
if(g.isDoubleTap({{t:100,x:10,y:10}},{{t:900,x:12,y:11}},450,14)) fails.push('yavas');
if(g.isDoubleTap({{t:100,x:10,y:10}},{{t:300,x:80,y:11}},450,14)) fails.push('uzak');
if(g.isDoubleTap(null,{{t:300,x:1,y:1}},450,14)) fails.push('onceki yok');
if(fails.length){{console.error(fails.join(';'));process.exit(1)}}
"#
    );
    let p = std::env::temp_dir().join("zephyr_ytprev_test.js");
    std::fs::write(&p, harness).unwrap();
    let out = Command::new("node").arg(&p).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
