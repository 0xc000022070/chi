use axum::response::Html;
use maud::{DOCTYPE, Markup, PreEscaped, html};

use crate::{Ctx, Role};

const CSS: &str = "
:root{color-scheme:dark;--bg:#18191b;--surface:#222427;--ink:#eff0f1;--muted:#a3a7ad;--line:#3a3d42;--accent:#ff4a1f;--link:#ff7a57;--bad:#ff8f8f;--bad-bg:#4a2323;--warn:#f0c674;--warn-bg:#43371b;--good:#8fd6a4;--good-bg:#1f3a29}
@media(prefers-color-scheme:light){:root{color-scheme:light;--bg:#f3f3f1;--surface:#e8e8e5;--ink:#18191b;--muted:#5c6066;--line:#cfcfca;--link:#b8300c;--bad:#a61b1b;--bad-bg:#f6d9d6;--warn:#7a5600;--warn-bg:#f3e6c0;--good:#17633a;--good-bg:#d5ecdc}}
@font-face{font-family:sans;src:url(/sans.woff2) format('woff2');font-weight:400 600;font-display:swap}
@font-face{font-family:mono;src:url(/mono.woff2) format('woff2');font-weight:400 600;font-display:swap}
*{box-sizing:border-box}
body{margin:0;font:16px/1.5 sans,system-ui,sans-serif;background:var(--bg);color:var(--ink);-webkit-text-size-adjust:100%}
:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
a{color:inherit}
nav{display:flex;gap:4px;align-items:center;height:56px;padding:0 16px;border-bottom:1px solid var(--line);position:sticky;top:0;z-index:1;background:var(--bg);overflow-x:auto;white-space:nowrap}
nav a{display:flex;align-items:center;height:44px;padding:0 12px;border-radius:6px;color:var(--muted);text-decoration:none;transition:color .15s,background .15s}
nav a:hover{color:var(--ink);background:var(--surface)}
nav b{margin-right:12px}
nav form{margin-left:auto}
nav b a{padding-left:0;color:var(--ink);font-weight:600;letter-spacing:-.01em}
nav b a:hover{background:none}
nav b a::before{content:'';width:10px;height:10px;margin-right:8px;border-radius:2px;background:var(--accent)}
main{max-width:880px;margin:0 auto;padding:32px 16px 96px}
h1{font-size:28px;line-height:1.2;font-weight:600;letter-spacing:-.02em;margin:0 0 16px;overflow-wrap:anywhere}
h2{font-size:20px;line-height:1.3;font-weight:600;letter-spacing:-.01em;margin:48px 0 12px}
p{margin:0 0 16px}
main a:not(.row){color:var(--link);text-underline-offset:3px;overflow-wrap:anywhere}
.row{display:block;margin:0 -12px;padding:16px 12px;border-bottom:1px solid var(--line);text-decoration:none}
a.row{transition:background .15s}
a.row:hover{background:var(--surface);border-radius:6px;border-color:transparent}
a.row:active{transform:translateY(1px)}
.row strong{display:block;font-weight:600;overflow-wrap:anywhere}
.dim,.row span,dt{color:var(--muted)}
.row span,span.dim,dt{font-size:13px}
.row>span{overflow-wrap:anywhere}
.badge{display:inline-block;padding:0 8px;border-radius:4px;background:var(--surface);font-size:13px;font-weight:500;line-height:22px}
.row .badge{color:var(--ink)}
.error,.fatal,.failure,.failed,.row .error,.row .fatal,.row .failed{color:var(--bad)}
.badge.error,.badge.fatal,.badge.failed{background:var(--bad-bg)}
.badge.warning,.row .badge.warning,.badge.uploading,.row .badge.uploading{color:var(--warn);background:var(--warn-bg)}
.badge.finished,.row .badge.finished{color:var(--good);background:var(--good-bg)}
p.error{padding:12px 16px;border-radius:6px;background:var(--bad-bg)}
.tabs{display:flex;gap:4px;margin:0 -12px 8px;border-bottom:1px solid var(--line);overflow-x:auto;white-space:nowrap}
main .tabs a{display:flex;align-items:center;height:44px;padding:0 12px;border-bottom:2px solid transparent;color:var(--muted);text-decoration:none;transition:color .15s}
main .tabs a:hover{color:var(--ink)}
main .tabs a[aria-current]{color:var(--ink);font-weight:500;border-color:var(--accent)}
.tabs .end{margin-left:auto}
pre,code{font:13px/1.6 mono,ui-monospace,monospace}
pre{overflow-x:auto;padding:12px;border-radius:6px;background:var(--surface);margin:8px 0;white-space:pre-wrap;overflow-wrap:anywhere}
.frame{padding:12px 0;border-bottom:1px solid var(--line);overflow-wrap:anywhere}
.reply{margin:10px 0 0 18px;padding-left:12px;border-left:2px solid var(--line)}
.lib{opacity:.55}
dl{display:grid;grid-template-columns:max-content 1fr;gap:8px 24px;align-items:baseline;margin:0 0 16px;padding:16px;border:1px solid var(--line);border-radius:8px}
dd{margin:0;overflow-wrap:anywhere}
form.inline{display:inline}
label{display:block;margin-bottom:16px;font-size:13px;font-weight:500;color:var(--muted)}
input,select,button{font:inherit;font-size:16px;color:var(--ink);border:1px solid var(--line);border-radius:6px}
input,select{height:48px;max-width:100%;padding:0 12px;background:var(--bg);transition:border-color .15s}
input:hover,select:hover{border-color:var(--muted)}
input::placeholder{color:var(--muted)}
label input,label select,input[type=search]{display:block;width:100%;margin-top:4px}
main>form,[data-live]>form{margin:16px 0}
main>form:first-child{margin-top:0}
form.stack{max-width:420px}
.row .inline{display:inline-block;margin-top:8px}
.inline input,.inline select{height:44px}
button,main a.button{height:44px;padding:0 24px;background:none;font-weight:500;cursor:pointer;transition:background .15s,border-color .15s,transform .1s}
button:hover,a.button:hover{background:var(--surface);border-color:var(--muted)}
button:active,a.button:active{transform:translateY(1px)}
button::first-letter{text-transform:uppercase}
button.primary{background:#d63c14;border-color:#d63c14;color:#fff}
button.primary:hover{background:#bf3410;border-color:#bf3410}
main a.button{display:flex;align-items:center;justify-content:center;max-width:420px;margin-bottom:12px;border:1px solid var(--line);border-radius:6px;color:var(--ink);text-decoration:none}
form.stack .primary{width:100%}
.or{display:flex;align-items:center;gap:12px;max-width:420px;margin:24px 0;font-size:13px;color:var(--muted)}
.or::before,.or::after{content:'';flex:1;border-top:1px solid var(--line)}
.inline button{padding:0 16px}
nav button{height:36px;padding:0 12px;font-size:14px;color:var(--muted)}
.glyph,.row .glyph{margin-right:8px;font:600 13px/1 mono,ui-monospace,monospace;color:var(--accent);white-space:pre}
summary{display:flex;gap:12px;align-items:center;min-height:44px;cursor:pointer;list-style:none}
summary::-webkit-details-marker{display:none}
summary>div{flex:1;min-width:0}
summary .glyph{width:2ch;margin:0}
details form{margin-top:16px}
details.add{margin-top:8px}
details.add summary{color:var(--muted);font-weight:500}
details.add summary:hover{color:var(--ink)}
details.add summary::before{content:'+';font:600 13px/1 mono,ui-monospace,monospace;color:var(--accent)}
details.add[open] summary::before{content:'-'}
.actions{display:flex;gap:8px;flex-wrap:wrap;margin-bottom:12px}
.quick{display:flex;gap:8px;flex-wrap:wrap;margin-bottom:16px}
.chips{display:flex;gap:8px;flex-wrap:wrap;margin:-8px 0 24px}
main .chips a{display:flex;align-items:center;height:32px;padding:0 10px;border:1px solid var(--line);border-radius:16px;font:13px/1 mono,ui-monospace,monospace;color:var(--muted);text-decoration:none}
main .chips a:hover{color:var(--ink);border-color:var(--muted)}
main .chips a[aria-pressed=true]{color:var(--ink);border-color:var(--accent);background:var(--surface)}
.tiles{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:12px;margin-bottom:16px}
.tile{padding:14px 16px;border:1px solid var(--line);border-top:3px solid var(--app);border-radius:8px}
main .tile a{color:var(--ink);text-decoration:none}
.tile>a{display:flex;align-items:center;gap:8px;margin-bottom:8px;font-weight:600}
.tile svg,.crumb svg,.focus svg{flex:none;width:16px;height:16px;color:var(--app,var(--muted))}
.tile div{display:grid;grid-template-columns:1fr 1fr;gap:8px}
.tile b{display:block;font-size:24px;line-height:1.2;font-weight:600;letter-spacing:-.02em}
.tile div a:hover b{text-decoration:underline}
.tile span{font-size:12px;color:var(--muted)}
.tile .hot b{color:var(--bad)}
main:has(.tiles){max-width:none}
.crumb{display:flex;align-items:center;gap:8px;height:40px;margin:-12px 0 16px;border-bottom:1px solid var(--line);color:var(--muted);white-space:nowrap;overflow:hidden}
.crumb strong{color:var(--ink);font-weight:600}
.crumb span{overflow:hidden;text-overflow:ellipsis}
.crumb span::first-letter{text-transform:uppercase}
.focus{max-width:640px}
.choices{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px;margin-bottom:24px}
button.choice{display:flex;flex-direction:column;gap:8px;height:auto;padding:20px;text-align:left}
.choice strong{font-size:16px}
.choice span{font-size:13px;font-weight:400;color:var(--muted)}
.choice span:last-child{display:flex;gap:6px}
.focus label{min-height:48px;margin:0;border-bottom:1px solid var(--line);font-size:inherit;color:var(--ink);cursor:pointer}
form.focus label input[type=checkbox]{order:1;margin:0 0 0 auto}
.focus .primary{margin-top:24px}
body:has(.welcome)>nav,body:has(.welcome) #drawer,body:has(.welcome) #status{display:none}
body.org:has(.welcome){padding-left:0}
body.org:has(.welcome) main{max-width:672px;margin:12vh auto 0}
h2.day{margin:32px 0 0;font-size:13px;font-weight:600;letter-spacing:.06em;color:var(--muted)}
.pin{margin-bottom:24px}.pin .actions{align-items:center;justify-content:space-between;margin:0}
button.resolved{color:var(--good);background:var(--good-bg);border-color:var(--good)}
button.ignored{color:var(--warn);background:var(--warn-bg);border-color:var(--warn)}
button.open{color:var(--bad);background:var(--bad-bg);border-color:var(--bad)}
dialog{width:min(480px,calc(100% - 32px));padding:24px;border:1px solid var(--line);border-radius:8px;background:var(--bg);color:var(--ink)}
dialog::backdrop{background:rgb(0 0 0/.5)}
dialog.compose,dialog.peek{width:min(760px,calc(100% - 24px));max-height:calc(100% - 48px);padding:16px 20px}dialog.compose h1{font-size:13px;margin:0 0 8px}
#create textarea{width:100%;border:0;background:none;resize:vertical}#create .actions{display:flex;justify-content:flex-end;align-items:center;gap:12px;border-top:1px solid var(--line);padding-top:12px}
.chip.breached,dd.breached{color:var(--bad);border-color:var(--bad)}
.milestone{display:grid;grid-template-columns:1fr auto 64px auto;gap:8px;align-items:center;margin:4px 0;font-size:13px}
label:has(>input[type=checkbox]){display:flex;align-items:center;gap:8px}label>input[type=checkbox]{flex:none;width:16px;height:16px;margin:0}
form.settings select{width:auto}
button.link{height:auto;padding:0 4px;border:0;background:none;color:var(--muted)}
dialog h2{margin-top:0}
dialog .actions{margin:8px 0 0}
h2+.dim{margin-top:-4px}
#status{position:fixed;bottom:0;left:0;right:0;display:flex;gap:24px;align-items:center;height:36px;padding:0 16px;border-top:1px solid var(--line);background:var(--surface);font:13px/1 mono,ui-monospace,monospace;color:var(--muted);white-space:nowrap;overflow:hidden;-webkit-touch-callout:none;user-select:none}
.lane{flex:1;min-width:0;height:100%;overflow:hidden}
.track{display:flex;width:max-content;height:100%}
.track>span{display:flex;gap:24px;height:100%;padding-right:48px}
.track>span+span{display:none}
.run .track>span+span{display:flex}
.run .track{animation:ticker linear infinite}
.run:hover .track,.hold .track{animation-play-state:paused}
@keyframes ticker{to{transform:translateX(-50%)}}
#tip{position:fixed;left:12px;right:12px;bottom:44px;z-index:2;padding:10px 12px;border:1px solid var(--line);border-radius:6px;background:var(--surface);font:13px/1.5 mono,ui-monospace,monospace;color:var(--muted);overflow-wrap:anywhere;box-shadow:0 4px 16px rgb(0 0 0/.25)}
#tip b:not(:first-child){margin-left:1ch}
#tip b{margin-right:1ch;color:var(--ink);font-weight:500}
#tip div{margin-top:6px;color:var(--ink)}
#status a{display:flex;gap:8px;align-items:center;height:100%;color:inherit;text-decoration:none}
#status a:hover{color:var(--ink)}
#status b{font-weight:500;color:var(--ink)}
#status .hot{color:var(--bad)}
#status .calm{color:var(--good)}
#status::after{content:'● live';margin-left:auto;color:var(--good)}
#status.off::after{content:'○ offline';color:var(--bad)}
.app nav>a{display:none}
#menu{display:flex;flex-direction:column;justify-content:center;gap:5px;width:44px;height:44px;margin-left:-10px;padding:0 10px;border:0;background:none}
#menu i{display:block;width:22px;height:2px;border-radius:1px;background:var(--ink)}
#menu i:nth-child(2){width:15px}
#menu:hover i:nth-child(2){width:22px}
#scrim{position:fixed;inset:0;z-index:2;background:rgb(0 0 0/.5);opacity:0;pointer-events:none;transition:opacity .2s}
#drawer{position:fixed;top:0;bottom:0;left:0;z-index:3;width:min(300px,85vw);padding:12px 12px 48px;overflow-y:auto;background:var(--bg);border-right:1px solid var(--line);transform:translateX(-100%);visibility:hidden;transition:transform .2s,visibility .2s}
.menu #drawer{transform:none;visibility:visible}.menu #scrim{opacity:1;pointer-events:auto}
#drawer h3{margin:20px 12px 4px;font-size:12px;font-weight:600;letter-spacing:.06em;text-transform:uppercase;color:var(--muted)}
#drawer a,#drawer [aria-disabled]{display:flex;align-items:center;height:44px;padding:0 12px;border-radius:6px;color:var(--ink);text-decoration:none}
#drawer [aria-disabled]{color:var(--muted);cursor:not-allowed}
#drawer a:hover,#drawer a[aria-current]{background:var(--surface)}
#drawer form{display:block;margin:12px 12px 0}#drawer form button{width:100%}
#get-app{display:none;gap:12px;align-items:center;padding:8px 8px 8px 16px;border-bottom:1px solid var(--line);background:var(--surface);font-size:14px}
.android #get-app{display:flex}
#get-app span{flex:1}
#get-app a{font-weight:500;color:var(--link)}
#get-app button{height:36px;padding:0 12px;border:0;color:var(--muted)}
textarea{display:block;width:100%;min-height:120px;margin-top:4px;padding:12px;font:inherit;font-size:16px;color:var(--ink);background:var(--bg);border:1px solid var(--line);border-radius:6px;resize:vertical}
textarea.code{font:13px/1.6 mono,ui-monospace,monospace}
.md{overflow-wrap:anywhere}.md img{max-width:100%;border-radius:6px}.md table{border-collapse:collapse}.md td,.md th{border:1px solid var(--line);padding:4px 8px}.md blockquote{margin:0;padding-left:12px;border-left:3px solid var(--line);color:var(--muted)}
kbd{font:12px mono,ui-monospace,monospace;padding:1px 6px;border:1px solid var(--line);border-radius:4px}
.board{display:flex;gap:12px;overflow-x:auto;margin:0 -16px;padding:0 16px 16px}
.board section{flex:0 0 260px;min-height:120px;padding:8px;border-radius:8px;background:var(--surface)}
.board section.over{outline:2px dashed var(--accent)}
.board h3{margin:0 0 8px;font-size:13px;font-weight:600;color:var(--muted)}
.card{display:block;margin-bottom:8px;padding:8px 10px;border:1px solid var(--line);border-radius:6px;background:var(--bg);text-decoration:none;font-size:14px;cursor:grab}
.card span{display:block;font-size:12px;color:var(--muted)}
main:has(.board){max-width:none}
.split{display:grid;grid-template-columns:1fr 260px;gap:32px}
.split aside dl{grid-template-columns:1fr;gap:0}.split aside dd{margin-bottom:8px}
.split aside select,.split aside input{height:36px;width:100%;font-size:14px}
.p0{color:var(--muted)}.p1{color:var(--bad)}.p2{color:var(--warn)}
.badge.done,.badge.completed,.badge.ok{color:var(--good);background:var(--good-bg)}
.badge.in_progress,.badge.in_review,.badge.started,.badge.running,.badge.queued{color:var(--warn);background:var(--warn-bg)}
.badge.cancelled,.badge.duplicate{text-decoration:line-through}
.bar{height:6px;border-radius:3px;background:var(--surface);overflow:hidden}.bar i{display:block;height:100%;background:var(--good)}
#palette{padding:0}#palette input{width:100%;border:0;border-bottom:1px solid var(--line);border-radius:0}
#palette a{display:block;padding:10px 16px;text-decoration:none}#palette a[aria-selected]{background:var(--surface)}
#palette div{max-height:50vh;overflow-y:auto}
@media(max-width:600px){.split{grid-template-columns:1fr}nav{flex-wrap:wrap;height:auto;padding:6px 16px;overflow:visible}nav::after{content:'';order:1;flex-basis:100%}nav>a{order:2;padding:0 12px 0 0}nav>a:hover{background:none}dd:last-child{margin-bottom:0}main{padding-top:24px}h1{font-size:24px}form.stack{max-width:none}form.stack button{width:100%}dl{grid-template-columns:1fr;gap:0}dd{margin-bottom:12px}}
#drawer .head{display:flex;align-items:center;gap:4px;margin-bottom:8px}
#drawer .head .org::before{content:'';flex:none;width:10px;height:10px;margin-right:8px;border-radius:2px;background:var(--app,var(--ink))}
#drawer .head .org{flex:1;font-weight:600;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
#drawer .head button,#drawer .head .compose{flex:0 0 auto;width:32px;height:32px;padding:0;justify-content:center;border:0;border-radius:6px;background:none;color:var(--muted);font-size:18px}
#drawer .head button:hover,#drawer .head .compose:hover{background:var(--surface);color:var(--ink)}
#drawer .count{margin-left:auto;font-size:12px;font-weight:500;color:var(--muted)}
#drawer details summary{min-height:32px;padding:0 12px;font-weight:500;color:var(--ink);border-radius:6px}
#drawer details summary:hover{background:var(--surface)}
#drawer details a{padding-left:28px}
#drawer .apps{display:grid;grid-template-columns:1fr 1fr;gap:2px;margin-bottom:10px;padding:4px;border-radius:8px;background:var(--surface)}
#drawer .apps a{gap:6px;justify-content:center;font-size:13px;font-weight:500;color:var(--muted)}
#drawer .apps a:hover{background:var(--line);color:var(--ink)}
#drawer .apps a:first-child{grid-column:1/-1}
#drawer a{gap:10px}#drawer a svg,#drawer .head button svg,nav>a svg{flex:none;width:15px;height:15px;color:var(--muted)}nav>a{gap:6px}
#drawer .apps svg{width:15px;height:15px;color:var(--app)}
#drawer a[aria-current]{color:var(--ink);font-weight:500}
#drawer .apps a[aria-current]{background:var(--app);color:#101214}
#drawer .apps a:first-child[aria-current]{background:var(--ink);color:var(--bg)}
#drawer .apps a[aria-current] svg{color:inherit}
#drawer .foot{margin-top:auto;padding-top:16px}
#drawer .foot form{margin:0}
#drawer .foot button{padding:0 12px;border:0;font-weight:400;text-align:left;color:var(--muted)}
.tracker{--app:#5e6ad2}.errors{--app:#ff4a1f}.cicd{--app:#2ec4b6}.agents{--app:#f2b33d}
body.tracker{--accent:#5e6ad2;--link:#9aa2ff}
body.tracker button.primary{background:#5e6ad2;border-color:#5e6ad2}
body.tracker button.primary:hover{background:#4f5ac0;border-color:#4f5ac0}
body.tracker #status{display:none}
.issues{margin:0 -12px}
.group{display:flex;align-items:center;gap:8px;margin:8px 0 0;padding:8px 12px;font-size:13px;font-weight:500;background:var(--surface);border-radius:4px}
.line{position:relative;display:flex;align-items:center;gap:10px;min-height:40px;padding:0 12px;border-bottom:1px solid var(--line);font-size:14px;color:var(--ink);text-decoration:none}
.line:hover,.line.at{background:var(--surface)}
.line .id{width:64px;flex:none;color:var(--muted);font-size:13px;font-variant-numeric:tabular-nums}
.line .title{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--ink);text-decoration:none}
.line a.title::after{content:'';position:absolute;inset:0}
.line input{position:relative;z-index:1;width:14px;height:14px;margin:0}
.line .meta{display:flex;gap:6px;flex:none;overflow:hidden}
.line .when{width:72px;flex:none;text-align:right;color:var(--muted);font-size:12px}
.icon{flex:none;color:var(--muted)}
.chip{display:inline-flex;align-items:center;gap:6px;height:22px;padding:0 8px;border:1px solid var(--line);border-radius:11px;font-size:12px;color:var(--muted);white-space:nowrap}
.reactions fieldset{display:flex;gap:6px;flex-wrap:wrap;align-items:center;border:0;padding:0;margin:8px 0 0}.reactions details{display:flex;gap:6px}.reactions details[open]{display:flex}.reactions summary{list-style:none;cursor:pointer}.reactions button.chip{cursor:pointer;background:none}.reactions button[aria-pressed=true]{border-color:var(--accent);color:var(--ink)}
.timeline{position:relative;margin-top:16px}.timeline .tl-lane{display:grid;grid-template-columns:200px 1fr;align-items:center;min-height:36px;border-bottom:1px solid var(--line)}.timeline .tl-lane>a{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;padding-right:12px}.timeline .tl-track{position:relative;height:36px}.timeline .tl-track::after{content:'';position:absolute;left:var(--today);top:0;bottom:0;border-left:1px solid var(--accent)}.timeline .tl-months span{position:absolute;top:10px;font-size:12px;color:var(--muted);border-left:1px solid var(--line);padding-left:4px}.timeline .tl-bar{position:absolute;top:8px;height:20px;border-radius:4px;background:var(--accent);color:#fff;font-size:11px;line-height:20px;padding:0 6px;overflow:hidden;text-decoration:none}.timeline .tl-bar.at_risk{background:#f2c94c;color:#000}.timeline .tl-bar.off_track{background:var(--bad)}
.chip i{width:7px;height:7px;border-radius:50%;background:var(--accent)}
.avatar{display:inline-grid;place-items:center;flex:none;width:20px;height:20px;border-radius:50%;background:var(--accent);color:#fff;font-size:9px;font-weight:600}
.avatar.none{background:none;border:1px dashed var(--muted)}
.bulk{position:fixed;left:50%;bottom:20px;transform:translateX(-50%);z-index:2;display:flex;gap:8px;align-items:center;padding:8px 12px;border:1px solid var(--line);border-radius:8px;background:var(--surface);box-shadow:0 8px 24px #0006}
.bulk[hidden]{display:none}.bulk output{white-space:nowrap}.bulk select,.bulk button{height:32px;font-size:13px}
.head{display:flex;flex-wrap:wrap;gap:12px;align-items:center;justify-content:space-between;margin-bottom:12px}.head h1,.head h2{margin:0}
.links{display:flex;gap:4px;align-items:center}.links a{padding:4px 10px;border-radius:6px;color:var(--muted);text-decoration:none;font-size:13px}.links a[aria-current]{background:var(--surface);color:var(--ink)}
main .links a.button,main .head a.button{margin:0;padding:4px 12px;background:var(--accent);border-color:var(--accent);color:#fff}
.toolbar{display:flex;align-items:center;gap:12px;margin-bottom:8px}.toolbar .tabs{flex:1;margin-bottom:0}
details.display{position:relative}details.display summary{cursor:pointer;padding:4px 10px;border:1px solid var(--line);border-radius:6px;font-size:13px;list-style:none}
details.display form{position:absolute;right:0;top:32px;z-index:2;display:grid;gap:8px;width:240px;padding:12px;border:1px solid var(--line);border-radius:8px;background:var(--bg)}
details.display select{width:100%;height:32px;font-size:13px}
.meter{display:inline-block;width:60px;height:6px;border-radius:3px;background:var(--line);vertical-align:middle;overflow:hidden}.meter i{display:block;height:100%;background:var(--accent)}
.health{display:inline-flex;align-items:center;gap:6px;font-size:13px}.health i{width:8px;height:8px;border-radius:50%;background:var(--muted)}.health.good i{background:#4cb782}.health.warn i{background:#f2c94c}.health.bad i{background:#eb5757}
.table .thead,.table .trow{display:grid;grid-template-columns:minmax(0,3fr) 1fr 60px 100px 100px 120px;gap:12px;align-items:center;min-height:44px;padding:0 12px;border-bottom:1px solid var(--line)}
.table .insight{grid-template-columns:minmax(0,2fr) 1fr 1fr}.table .customers{grid-template-columns:minmax(0,2fr) 1fr 1fr 90px 90px}
.table .thead{min-height:32px;font-size:12px;color:var(--muted)}.table .trow{color:var(--ink);text-decoration:none;font-size:14px}.table .trow:hover{background:var(--surface)}
.table .trow>span:first-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.stats{display:flex;gap:32px;margin:12px 0}.stats div{display:grid;gap:2px}.stats strong{font-size:20px}
.burnup{display:block;width:100%;max-width:720px;height:auto;margin:8px 0 24px;color:var(--ink)}
.triage{display:flex;align-items:center;gap:8px}.triage .line{flex:1}
form.plan input.big{width:100%;padding:4px 0;border:0;background:none;font-size:24px;font-weight:600}form.plan fieldset{margin:0;padding:0;border:0}
.props{display:flex;flex-wrap:wrap;gap:8px;margin:12px 0}.props label{display:grid;gap:2px;font-size:12px;color:var(--muted)}.props select,.props input{height:32px;font-size:13px}
.empty{padding:48px 0;text-align:center;color:var(--muted)}
@media(max-width:600px){.line .meta,.line .when,.table .thead{display:none}.table .trow{grid-template-columns:1fr auto}.table .trow>span:not(:first-child):not(:last-child){display:none}.table .trow.insight{grid-template-columns:minmax(0,1fr) auto auto}.table .trow.insight>span:not(:first-child){display:block}.toolbar{flex-wrap:wrap}.toolbar .tabs{flex-basis:100%}
.head{flex-wrap:wrap;gap:8px}.head .links{max-width:100%;overflow-x:auto;white-space:nowrap}
.bulk{left:8px;right:8px;transform:none;overflow-x:auto}.bulk>*{flex:none}
.milestone{grid-template-columns:1fr auto auto}.milestone>:nth-child(3){display:none}}
@media(min-width:900px){
body.org{padding-left:244px}
body.org>nav{display:none}
#drawer{display:flex;flex-direction:column;width:244px;transform:none;visibility:visible;padding:10px 8px 12px;background:var(--bg)}
#drawer>*{flex:none}
#drawer .foot button{height:30px;padding:0 10px;font-size:14px}
#scrim{display:none}
#drawer a,#drawer [aria-disabled]{height:30px;font-size:14px;padding:0 10px}
#drawer h3{margin:16px 10px 2px;font-size:12px;text-transform:none;letter-spacing:0}
#status{left:244px}
body.org main{padding:20px 28px 64px}
body.tracker main,body.errors main,body.cicd main,body.agents main{max-width:none}
body.org{font-size:14px}
body.org h1{font-size:22px}
}
@media(prefers-reduced-motion:reduce){*{transition:none!important}.run .track{animation:none}.lane{overflow-x:auto}}
";

const ICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='6' fill='%2318191b'/%3E%3Crect x='9' y='9' width='14' height='14' rx='3' fill='%23ff4a1f'/%3E%3C/svg%3E";

const IN_APP: &str = "const u=navigator.userAgent;document.documentElement.className=u.includes('chi-app')?'app':/Android/.test(u)&&!localStorage.noapp?'android':''";

const LIVE: &str = r#"const s=document.getElementById('status'),tip=document.getElementById('tip');let last,timer,held,skip=0;
function fit(){const l=s.firstChild;if(!l)return;const w=l.firstChild.firstChild.scrollWidth;s.classList.toggle('run',w>l.clientWidth);l.firstChild.style.animationDuration=w/40+'s'}
function paint(h){if(h===last)return;last=h;s.innerHTML='<div class=lane><div class=track><span>'+h+'</span><span inert>'+h+'</span></div></div>';fit()}
async function tick(){if(document.hidden||held)return;try{const r=await fetch('status');if(!r.ok)throw 0;paint(await r.text());s.classList.remove('off')}catch{s.classList.add('off')}}
function show(a){held=a;tip.replaceChildren(...a.cloneNode(true).childNodes);if(a.title&&!a.textContent.includes(a.title)){const d=document.createElement('div');d.textContent=a.title;tip.append(d)}tip.hidden=false}
function up(){clearTimeout(timer);s.classList.remove('hold');tip.hidden=true;if(held)skip=Date.now();held=null}
s.addEventListener('touchstart',e=>{const a=e.target.closest('a');if(!a)return;s.classList.add('hold');timer=setTimeout(show,450,a)},{passive:true});
s.addEventListener('touchmove',()=>held||up(),{passive:true});
s.addEventListener('touchend',up);s.addEventListener('touchcancel',up);
s.addEventListener('click',e=>{if(Date.now()-skip<800)e.preventDefault()},true);
s.addEventListener('contextmenu',e=>e.preventDefault());
let sx,sy;addEventListener('touchstart',e=>{const t=e.touches[0];sx=e.touches.length>1||e.target.closest('pre,input,select,.tabs,#status,dialog')?null:t.clientX;sy=t.clientY},{passive:true});
addEventListener('touchend',e=>{if(sx==null)return;const t=e.changedTouches[0],dx=t.clientX-sx,dy=t.clientY-sy;sx=null;if(Math.abs(dx)<80||Math.abs(dx)<2*Math.abs(dy))return;const a=[...document.querySelectorAll('.tabs a')],i=a.findIndex(x=>x.hasAttribute('aria-current')),n=i<0?null:a[i+(dx<0?1:-1)];if(n)location=n.href});
addEventListener('resize',fit);tick();setInterval(tick,30000);document.addEventListener('visibilitychange',tick);
let due=false;const busy=()=>document.activeElement?.matches('input,textarea,select')||document.querySelector('dialog[open],details.row[open]');
function settle(){if(due&&!busy())location.reload()}addEventListener('focusout',()=>setTimeout(settle,300));
if(window.EventSource){let es;const live=()=>{es=new EventSource('events');es.onmessage=e=>{tick();if(document.querySelector('[data-live~="'+e.data+'"]')){due=true;settle()}}};live();addEventListener('pagehide',()=>es.close());addEventListener('pageshow',e=>{if(e.persisted)live()})}
const pal=document.getElementById('palette'),pin=pal.querySelector('input'),plist=pal.querySelector('div');let pseq=0;
function pick(d){const a=[...plist.children],i=a.findIndex(x=>x.hasAttribute('aria-selected'));a[i]?.removeAttribute('aria-selected');const n=a[(i+d+a.length)%a.length];if(n){n.setAttribute('aria-selected','');n.scrollIntoView({block:'nearest'})}}
async function find(){const q=pin.value.trim(),n=++pseq;const r=await fetch('search.json?q='+encodeURIComponent(q)).then(r=>r.ok?r.json():[]).catch(()=>[]);if(n!==pseq)return;plist.replaceChildren(...r.map(x=>{const a=document.createElement('a');a.href=x.url;a.textContent=x.title;if(x.hint){const s=document.createElement('span');s.className='dim';s.textContent=' '+x.hint;a.append(s)}return a}));if(q){const a=document.createElement('a');a.href='search?q='+encodeURIComponent(q);a.textContent='search everywhere for “'+q+'”';plist.append(a)}pick(1)}
pin.addEventListener('input',find);pin.addEventListener('keydown',e=>{if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();pick(e.key==='ArrowDown'?1:-1)}else if(e.key==='Enter'){e.preventDefault();const a=plist.querySelector('[aria-selected]');if(a)location=a.href}});
function palette(){pin.value='';pal.showModal();find()}
const tk=(location.pathname.match(/\/(?:team\/|issues\/)([A-Za-z0-9]+)/)||[])[1];const go=document.body.classList.contains('tracker')?{i:'inbox',m:'my-issues',p:'plans',v:'views',...(tk?{c:'team/'+tk.toUpperCase()+'/cycles',v:'team/'+tk.toUpperCase()+'/cycles/current'}:{}),d:'docs',s:'settings',e:'issues?q=-status:triage',a:'issues?q=status:todo,in_progress,in_review',b:'issues?q=status:backlog',t:'projects'}:{h:'.',l:'activity',f:'search',i:'issues',p:'plans',d:'docs',n:'inbox',e:'bugs',b:'builds',a:'agents',s:'settings',m:'my-issues'};let g=0;
const root=document.documentElement,menu=document.getElementById('menu'),drawer=document.getElementById('drawer');
function side(o){root.classList.toggle('menu',o);menu.setAttribute('aria-expanded',o);if(o)drawer.querySelector('a').focus()}
menu.onclick=()=>side(!root.classList.contains('menu'));document.getElementById('scrim').onclick=()=>side(false);
function mark(){for(const a of drawer.querySelectorAll('a'))if(a.pathname===location.pathname&&a.search===location.search)a.setAttribute('aria-current','page')}mark();
document.getElementById('find').onclick=palette;
const tm=document.getElementById('teams'),nk='chi-nav '+document.baseURI;
function nav(n){const u=document.getElementById('unread');if(u)u.textContent=n.unread||'';if(!tm)return;tm.replaceChildren(...n.teams.map(t=>{const d=document.createElement('details'),s=document.createElement('summary');d.open=localStorage.getItem('team '+t.key)!=='0';d.ontoggle=()=>localStorage.setItem('team '+t.key,d.open?1:0);s.textContent=t.name;d.append(s);for(const[h,name,n]of t.links){const a=document.createElement('a');a.href=h;a.textContent=name;if(n){const b=document.createElement('b');b.className='count';b.textContent=n;a.append(b)}d.append(a)}return d}));mark()}
try{nav(JSON.parse(sessionStorage.getItem(nk)))}catch{}fetch('nav.json').then(r=>r.ok?r.json():null).then(n=>{if(n){sessionStorage.setItem(nk,JSON.stringify(n));nav(n)}}).catch(()=>{});
document.getElementById('pin').onsubmit=e=>{const f=e.target.elements;f.name.value=document.title.replace(/ · chi$/,'');f.url.value=(location.pathname+location.search).slice(new URL(document.baseURI).pathname.length)||'.'};
const cmp=document.createElement('dialog');cmp.className='compose';cmp.setAttribute('aria-label','New issue');document.body.append(cmp);
async function compose(h){const r=await fetch(h).catch(()=>null);const f=r?.ok&&new DOMParser().parseFromString(await r.text(),'text/html').getElementById('create');if(!f){location=h;return}cmp.replaceChildren(f);cmp.showModal();const el=f.elements,m=el.namedItem('more');el.title.focus();
f.onsubmit=async e=>{if(!m?.checked)return;e.preventDefault();const r=await fetch('issues?more=1',{method:'POST',body:new URLSearchParams(new FormData(f))});const p=f.querySelector('.actions output')||f.querySelector('.actions').appendChild(document.createElement('output'));if(r.ok){p.textContent='Created '+el.title.value;el.title.value='';el.description.value='';el.title.focus()}else p.textContent='Could not create the issue ('+r.status+')'}}
addEventListener('change',async e=>{const t=e.target;if(t.name!=='project'||!t.closest('#create'))return;const s=t.form.elements.namedItem('status'),r=await fetch('issues/new?project='+encodeURIComponent(t.value)).catch(()=>null);const n=r?.ok&&new DOMParser().parseFromString(await r.text(),'text/html').querySelector('#create select[name=status]');if(!n||!s)return;n.value=s.value;s.replaceWith(n)});
addEventListener('click',e=>{const a=e.target.closest('a[href^="issues/new"]');if(!a||e.button||e.metaKey||e.ctrlKey||e.shiftKey||a.closest('#create'))return;e.preventDefault();compose(a.getAttribute('href'))});
addEventListener('keydown',e=>{if(e.key==='Escape'&&root.classList.contains('menu')){side(false);return}if((e.metaKey||e.ctrlKey)&&e.key==='k'){e.preventDefault();palette();return}
if((e.metaKey||e.ctrlKey)&&(e.shiftKey||e.key==='.')){const t=document.querySelector('[data-key="mod+'+CSS.escape(e.key.toUpperCase())+'"]');if(t){e.preventDefault();t.matches('input,select,textarea')?t.focus():t.click();return}}
if(e.metaKey||e.ctrlKey||e.altKey||e.target.closest('input,textarea,select,[contenteditable]')||document.querySelector('dialog[open]'))return;
if(g&&go[e.key]){location=go[e.key];g=0;return}g=e.key==='g'?Date.now():0;if(g)return;
const t=document.querySelector('[data-key="'+CSS.escape(e.key)+'"]');if(t){e.preventDefault();t.matches('input,select,textarea')?t.focus():t.click();return}
if(e.key==='/'){const s=document.querySelector('main input[type=search]');if(s){e.preventDefault();s.focus()}}else if(e.key==='c'){compose('issues/new')}else if(e.key==='?'){document.getElementById('keys').showModal()}})"#;

pub const REPO_KINDS: [(&str, &str); 5] = [
    ("backend", ">_"),
    ("mobile", "[]"),
    ("web", "<>"),
    ("library", "{}"),
    ("cli", "$_"),
];

pub fn repo_glyph(kind: &str) -> &'static str {
    REPO_KINDS
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or("--", |(_, glyph)| glyph)
}

pub fn glyph(text: &str) -> Markup {
    html! { span.glyph aria-hidden="true" { (text) } }
}

fn frame(
    title: &str,
    base: &str,
    space: &str,
    nav: Markup,
    body: Markup,
    tail: Markup,
) -> Html<String> {
    Html(
        html! {
            (DOCTYPE)
            html lang="en" {
                head {
                    meta charset="utf-8";
                    meta name="viewport" content="width=device-width,initial-scale=1";
                    meta name="referrer" content="same-origin";
                    base href=(base);
                    link rel="icon" href=(ICON);
                    link rel="preload" href="/sans.woff2" as="font" type="font/woff2" crossorigin;
                    link rel="preload" href="/mono.woff2" as="font" type="font/woff2" crossorigin;
                    script { (PreEscaped(IN_APP)) }
                    title { (title) " · chi" }
                    style { (PreEscaped(CSS)) }
                }
                body class=(space) {
                    nav { (nav) }
                    aside #get-app {
                        span { "chi has an Android app" }
                        a href="/app.apk" download { "install" }
                        button aria-label="dismiss" onclick="localStorage.noapp=1;document.documentElement.className=''" { "✕" }
                    }
                    main { (body) }
                    (tail)
                }
            }
        }
        .into_string(),
    )
}

fn logout() -> Markup {
    html! { form.inline method="post" action="/logout" { button { "sign out" } } }
}

pub fn hub_page(title: &str, signed_in: bool, body: Markup) -> Html<String> {
    frame(
        title,
        "/",
        "",
        html! { b { a href="/" { "chi" } } @if signed_in { (logout()) } },
        body,
        html! {},
    )
}

pub const APPS: [(&str, &str, &str); 4] = [
    ("tracker", "Tracker", "my-issues"),
    ("errors", "Errors", "bugs"),
    ("cicd", "CI/CD", "builds"),
    ("agents", "Agents", "agents"),
];

/// The apps a saved focus turns on, in display order. A focus that names none turns on all of them.
pub fn enabled(saved: &str) -> Vec<&'static str> {
    let ids = || APPS.iter().map(|(id, ..)| *id);
    let picked: Vec<_> = ids()
        .filter(|id| saved.split(',').any(|name| name == *id))
        .collect();
    if picked.is_empty() {
        ids().collect()
    } else {
        picked
    }
}

/// The app a page of an org belongs to. Shared pages belong to none, unless only one app is on.
pub fn app_of(path: &str, apps: &[&'static str]) -> &'static str {
    match path.split('/').next().unwrap_or("") {
        "" | "activity" | "search" | "settings" | "setup" | "customize" => match apps {
            [only] => only,
            _ => "",
        },
        "bugs" => "errors",
        "builds" | "runs" | "devices" => "cicd",
        "agents" => "agents",
        _ => "tracker",
    }
}

const ICONS: &[(&str, &str)] = &[
    (
        "tracker",
        r#"<circle cx="8" cy="8" r="6"/><path d="M5.5 8.2l1.8 1.8 3.4-3.6"/>"#,
    ),
    (
        "errors",
        r#"<path d="M8 2.2L14.2 13H1.8z"/><path d="M8 6.5v3M8 11.3v.1"/>"#,
    ),
    (
        "cicd",
        r#"<circle cx="4" cy="3.5" r="1.7"/><circle cx="4" cy="12.5" r="1.7"/><circle cx="12" cy="6" r="1.7"/><path d="M4 5.2v5.6M12 7.7c0 2.6-3 2.3-5.6 3.3"/>"#,
    ),
    (
        "agents",
        r#"<rect x="2.5" y="5" width="11" height="8" rx="2"/><path d="M8 5V2.5M6 9v.1M10 9v.1"/>"#,
    ),
    ("activity", r#"<path d="M1.5 8h3l2-5 3 10 2-5h3"/>"#),
    (
        "inbox",
        r#"<path d="M2 9.5V13h12V9.5L12 3H4zM2 9.5h3.5l1 1.5h3l1-1.5H14"/>"#,
    ),
    (
        "search",
        r#"<circle cx="7" cy="7" r="4.5"/><path d="M10.5 10.5L14 14"/>"#,
    ),
    (
        "my-issues",
        r#"<circle cx="8" cy="5.5" r="2.5"/><path d="M3 13.5c.8-2.6 2.7-4 5-4s4.2 1.4 5 4"/>"#,
    ),
    (
        "plans",
        r#"<path d="M2 4.5c0-.6.4-1 1-1h3l1.5 1.5H13c.6 0 1 .4 1 1V12c0 .6-.4 1-1 1H3c-.6 0-1-.4-1-1z"/>"#,
    ),
    (
        "initiatives",
        r#"<path d="M3.5 14V2.5M3.5 3h8.5l-2 3 2 3H3.5"/>"#,
    ),
    (
        "pulse",
        r#"<path d="M2 12l3.5-4 3 2.5L14 4M10.5 4H14v3.5"/>"#,
    ),
    ("insights", r#"<path d="M3 13.5V9M8 13.5V3M13 13.5V6.5"/>"#),
    (
        "dashboards",
        r#"<rect x="2" y="2" width="12" height="12" rx="1.5"/><path d="M2 7h12M7 7v7"/>"#,
    ),
    (
        "customers",
        r#"<circle cx="6" cy="6" r="2.2"/><path d="M2 13c.5-2 2-3 4-3s3.5 1 4 3M10.5 3.8a2.2 2.2 0 0 1 0 4.4M11.5 10c1.4.3 2.2 1.3 2.5 3"/>"#,
    ),
    (
        "releases",
        r#"<path d="M8 2v8M4.5 6.5L8 10l3.5-3.5M3 13.5h10"/>"#,
    ),
    (
        "views",
        r#"<path d="M8 2l6 3-6 3-6-3zM2 8.5l6 3 6-3M2 11.5l6 3 6-3"/>"#,
    ),
    (
        "docs",
        r#"<path d="M4 1.8h5.5L12.5 5v9.2h-8.5zM9.5 1.8V5h3M6 8.5h4M6 11h4"/>"#,
    ),
    (
        "projects",
        r#"<rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/><rect x="5.5" y="2" width="5" height="5" rx="1"/>"#,
    ),
    (
        "archive",
        r#"<rect x="1.8" y="2.5" width="12.4" height="3.5" rx=".8"/><path d="M3 6v7.5h10V6M6.5 9h3"/>"#,
    ),
    (
        "bugs",
        r#"<circle cx="8" cy="8" r="6"/><path d="M8 5v3.5M8 11v.1"/>"#,
    ),
    (
        "bugs?status=resolved",
        r#"<circle cx="8" cy="8" r="6"/><path d="M5.5 8.2l1.8 1.8 3.4-3.6"/>"#,
    ),
    (
        "bugs?status=ignored",
        r#"<circle cx="8" cy="8" r="6"/><path d="M3.8 3.8l8.4 8.4"/>"#,
    ),
    (
        "bugs/projects",
        r#"<circle cx="5" cy="11" r="2.8"/><path d="M7 9l6.5-6.5M11 5l2 2"/>"#,
    ),
    (
        "builds",
        r#"<path d="M2.5 4.5L8 2l5.5 2.5v7L8 14l-5.5-2.5zM2.5 4.5L8 7l5.5-2.5M8 7v7"/>"#,
    ),
    ("runs", r#"<path d="M5 3l8 5-8 5z"/>"#),
    (
        "devices",
        r#"<rect x="4.5" y="1.8" width="7" height="12.4" rx="1.5"/><path d="M7.3 11.8h1.4"/>"#,
    ),
    (
        "agents?status=running",
        r#"<path d="M14 8a6 6 0 1 1-6-6"/>"#,
    ),
    (
        "agents?status=done",
        r#"<circle cx="8" cy="8" r="6"/><path d="M5.5 8.2l1.8 1.8 3.4-3.6"/>"#,
    ),
    (
        "agents?status=failed",
        r#"<circle cx="8" cy="8" r="6"/><path d="M6 6l4 4M10 6l-4 4"/>"#,
    ),
    (
        "settings",
        r#"<path d="M2 4.5h7M12 4.5h2M2 11.5h2M7 11.5h7"/><circle cx="10.5" cy="4.5" r="1.5"/><circle cx="5.5" cy="11.5" r="1.5"/>"#,
    ),
    (
        "setup",
        r#"<path d="M8 13.5S2 10 2 6a3 3 0 0 1 6-1 3 3 0 0 1 6 1c0 4-6 7.5-6 7.5z"/>"#,
    ),
    (
        "customize",
        r#"<path d="M3 13l6-6M10 2.5l.6 1.9 1.9.6-1.9.6-.6 1.9-.6-1.9-1.9-.6 1.9-.6z"/>"#,
    ),
    (
        "labels",
        r#"<path d="M2.5 2.5h5l6 6-5 5-6-6z"/><circle cx="5.5" cy="5.5" r=".8"/>"#,
    ),
    (
        "templates",
        r#"<rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><path d="M9 11.5h5M11.5 9v5"/>"#,
    ),
    (
        "pin",
        r#"<path d="M8 2l1.8 3.8 4.2.5-3.1 2.9.8 4.1L8 11.3l-3.7 2 .8-4.1L2 6.3l4.2-.5z"/>"#,
    ),
    (
        "",
        r#"<rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/>"#,
    ),
    (
        ".",
        r#"<rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/>"#,
    ),
];

/// The icon of an app or drawer link, the overview grid for "" or ".", nothing for an unknown name.
pub fn app_icon(id: &str) -> Markup {
    let Some((_, shape)) = ICONS.iter().find(|(name, _)| *name == id) else {
        return html! {};
    };
    html! {
        svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" { (PreEscaped(shape)) }
    }
}

type Links = &'static [(&'static str, &'static str)];

const YOU: Links = &[
    (".", "Overview"),
    ("activity", "Activity"),
    ("inbox", "Inbox"),
    ("search", "Search"),
];
const ORG: Links = &[
    ("settings", "Settings"),
    ("setup", "Setup"),
    ("customize", "Customize"),
];

fn sections(app: &str) -> Vec<(&'static str, Links)> {
    match app {
        "tracker" => vec![
            ("", &[("inbox", "Inbox"), ("my-issues", "My issues")]),
            (
                "Workspace",
                &[
                    ("plans", "Projects"),
                    ("initiatives", "Initiatives"),
                    ("pulse", "Pulse"),
                    ("insights", "Insights"),
                    ("dashboards", "Dashboards"),
                    ("customers", "Customers"),
                    ("releases", "Releases"),
                    ("views", "Views"),
                    ("docs", "Docs"),
                    ("projects", "Teams"),
                    ("archive", "Archive"),
                ],
            ),
        ],
        "errors" => vec![
            (
                "",
                &[
                    ("bugs", "Open"),
                    ("bugs?status=resolved", "Resolved"),
                    ("bugs?status=ignored", "Ignored"),
                ],
            ),
            ("Setup", &[("bugs/projects", "Projects and keys")]),
        ],
        "cicd" => vec![(
            "",
            &[
                ("builds", "Builds"),
                ("runs", "Runs"),
                ("devices", "Devices"),
            ],
        )],
        "agents" => vec![(
            "",
            &[
                ("agents", "All jobs"),
                ("agents?status=running", "Running"),
                ("agents?status=done", "Finished"),
                ("agents?status=failed", "Failed"),
            ],
        )],
        _ => vec![("", &YOU[1..])],
    }
}

fn tabs(app: &str) -> Links {
    match app {
        "tracker" => &[
            ("inbox", "Inbox"),
            ("my-issues", "My issues"),
            ("plans", "Projects"),
        ],
        _ => YOU,
    }
}

fn link(ctx: &Ctx, href: &str, name: &str) -> Markup {
    html! {
        @if href == "setup" && ctx.role < Role::Owner {
            span aria-disabled="true" title="owners only" { (name) " (owners only)" }
        } @else {
            a href=(href) { (app_icon(href)) (name) @if href == "inbox" { b.count #unread {} } }
        }
    }
}

pub fn org_page(ctx: &Ctx, title: &str, body: Markup) -> Html<String> {
    frame(
        title,
        &ctx.href("/"),
        &format!("org {}", ctx.app),
        html! {
            button #menu type="button" aria-label="menu" aria-controls="drawer" aria-expanded="false" { i {} i {} i {} }
            b { a href="/" { (ctx.org_name) } }
            @for (href, name) in tabs(ctx.app) { a href=(href) { (app_icon(href)) (name) } }
        },
        html! {
            @if let Some((id, name, _)) = APPS.iter().find(|(id, ..)| *id == ctx.app) {
                div.crumb { (app_icon(id)) strong { (name) } "/" span { (title) } }
            }
            (body)
        },
        html! {
            div #scrim {}
            aside #drawer aria-label="menu" {
                div.head {
                    a.org href="/" title="switch workspace" { (ctx.org_name) }
                    button #find type="button" aria-label="search" title="Search (Ctrl K)" { (app_icon("search")) }
                    a.compose href="issues/new" aria-label="new issue" title="New issue (c)" { "+" }
                }
                @if ctx.apps.len() > 1 {
                    div.apps {
                        a href="." { (app_icon("")) "Overview" }
                        @for (id, name, href) in APPS {
                            @if ctx.apps.contains(&id) {
                                a.(id) href=(href) aria-current=[(ctx.app == id).then_some("page")] { (app_icon(id)) (name) }
                            }
                        }
                    }
                }
                @for (section, links) in sections(ctx.app) {
                    @if !section.is_empty() { h3 { (section) } }
                    @for (href, name) in links { (link(ctx, href, name)) }
                }
                @if !ctx.pins.is_empty() {
                    h3 { "Favorites" }
                    @for pin in &ctx.pins { a href=(pin.url) { (app_icon("pin")) (pin.name) } }
                }
                @if ctx.app == "tracker" {
                    h3 { "Your teams" }
                    div #teams {}
                    h3 { "Org" }
                    @for (href, name) in [("labels", "Labels"), ("templates", "Templates")] { (link(ctx, href, name)) }
                }
                div.foot {
                    @for (href, name) in ORG { (link(ctx, href, name)) }
                    form #pin method="post" action="pins" { input type="hidden" name="name"; input type="hidden" name="url"; button { "Add page to favorites" } }
                    (logout())
                }
            }
            div #tip hidden {}
            footer #status aria-live="polite" {}
            dialog #palette aria-label="Go to" { form method="dialog" { input type="search" placeholder="Type a command or search issues, projects, docs" aria-label="Search"; } div role="listbox" {} }
            dialog #keys {
                h2 { "Keyboard shortcuts" }
                dl {
                    dt { kbd { "Ctrl K" } } dd { "command menu" }
                    dt { kbd { "c" } } dd { "new issue" }
                    dt { kbd { "/" } } dd { "search or filter this page" }
                    dt { kbd { "j" } " " kbd { "k" } } dd { "move down or up a list" }
                    dt { kbd { "x" } } dd { "select the focused issue" }
                    dt { kbd { "Enter" } } dd { "open the focused issue" }
                    dt { kbd { "s p a l" } } dd { "status, priority, assignee, labels of the open or selected issues" }
                    dt { kbd { "Shift P" } " " kbd { "Shift C" } } dd { "project, cycle of the open, focused or selected issues" }
                    dt { kbd { "Shift M" } " " kbd { "Shift E" } " " kbd { "Shift D" } " " kbd { "Shift S" } } dd { "project milestone, estimate, due date, subscribe on the open issue" }
                    dt { kbd { "i" } " " kbd { "r" } } dd { "assign the open issue to yourself, rename it" }
                    dt { kbd { "Space" } } dd { "peek at the focused issue" }
                    dt { kbd { "Ctrl Shift P" } " " kbd { "Ctrl Shift M" } } dd { "parent, team of the open issue" }
                    dt { kbd { "Shift H" } } dd { "remind me about the open issue in an hour" }
                    dt { kbd { "Ctrl ." } } dd { "copy the ID of the open issue" }
                    dt { kbd { "Ctrl Shift ." } } dd { "copy the git branch name of the open issue" }
                    dt { kbd { "Ctrl Shift ," } } dd { "copy the link of the open issue" }
                    dt { kbd { "e" } } dd { "edit the open issue" }
                    @if ctx.app == "tracker" {
                        dt { kbd { "g" } " then " kbd { "i m p v d s" } } dd { "inbox, my issues, projects, views, docs, settings" }
                        dt { kbd { "g" } " then " kbd { "c v" } } dd { "cycles, current cycle of the team you are in" }
                        dt { kbd { "g" } " then " kbd { "e a b" } } dd { "all, active and backlog issues" }
                    } @else {
                        dt { kbd { "g" } " then " kbd { "h l f" } } dd { "home, activity, search" }
                        dt { kbd { "g" } " then " kbd { "i p d n e b a s m" } } dd { "issues, projects, docs, inbox, errors, builds, agents, settings, my issues" }
                    }
                }
                form method="dialog" { button { "close" } }
            }
            script { (PreEscaped(LIVE)) }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_come_from_the_saved_focus_and_the_path() {
        assert_eq!(enabled("tracker"), ["tracker"]);
        assert_eq!(enabled("agents,errors,nope"), ["errors", "agents"]);
        assert_eq!(enabled("all").len(), APPS.len());
        let all = enabled("");
        assert_eq!(app_of("bugs/3", &all), "errors");
        assert_eq!(app_of("runs", &all), "cicd");
        assert_eq!(app_of("issues/CHI-1", &all), "tracker");
        assert_eq!(app_of("", &all), "");
        assert_eq!(app_of("settings", &["tracker"]), "tracker");
    }
}
