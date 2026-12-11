use std::process::Command;

#[test]
fn youtube_module_prunes_player_ads_only() {
    if Command::new("node").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        return;
    }
    let harness = format!(
        r#"
global.window=global; global.document={{hidden:true,querySelector:()=>null}};
{js}
const player=JSON.stringify({{playabilityStatus:{{}},streamingData:{{a:1}},adPlacements:[1],playerAds:[2],adSlots:[3],videoDetails:{{id:'x'}}}});
const o=JSON.parse(player);
const other=JSON.parse('{{"adPlacements":[1],"title":"not a player"}}');
const wrapped=JSON.parse(JSON.stringify({{playerResponse:JSON.parse(player)}}));
window.ytInitialPlayerResponse={{streamingData:{{}},adSlots:[1],keep:1}};
const fails=[];
if('adPlacements' in o||'playerAds' in o||'adSlots' in o) fails.push('player not pruned');
if(!o.streamingData||!o.videoDetails) fails.push('player data lost');
if(!('adPlacements' in other)) fails.push('non-player JSON modified');
if('adPlacements' in wrapped.playerResponse) fails.push('nested not pruned');
if('adSlots' in window.ytInitialPlayerResponse||window.ytInitialPlayerResponse.keep!==1) fails.push('initial response');
if(fails.length){{console.error(fails.join(';'));process.exit(1)}}
process.exit(0);
"#,
        js = zephyr_adblock::YOUTUBE_JS
    );
    let p = std::env::temp_dir().join("zephyr_yt_test.js");
    std::fs::write(&p, harness).unwrap();
    let out = Command::new("node").arg(&p).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
