use axum::response::Html;
use maud::{DOCTYPE, Markup, PreEscaped, html};

use crate::{Ctx, Role};

const CSS: &str = r"
:root{color-scheme:dark;--side:#0b0c0d;--bg:#111214;--surface:#191b1e;--raise:#212429;--hover:#17191c;--line:#24272b;--edge:#363a41;--ink:#eceded;--muted:#9399a2;--accent:#ff4a1f;--fill:#d63c14;--link:#ff8a6b;--bad:#ff8f8f;--bad-bg:#3a1d1e;--warn:#f0c674;--warn-bg:#352c17;--good:#7fd19a;--good-bg:#182d20;--shadow:0 12px 40px rgb(0 0 0/.5);--ctl:44px;--pad:16px}
@media(prefers-color-scheme:light){:root{color-scheme:light;--side:#f6f6f4;--bg:#fff;--surface:#f4f4f2;--raise:#eaeae7;--hover:#f8f8f7;--line:#e8e8e5;--edge:#d0d0cb;--ink:#191a1c;--muted:#62666d;--link:#b8300c;--bad:#a61b1b;--bad-bg:#fbe6e4;--warn:#7a5600;--warn-bg:#f8eecf;--good:#17633a;--good-bg:#e0f2e6;--shadow:0 12px 40px rgb(0 0 0/.16)}}
@font-face{font-family:sans;src:url(/sans.woff2) format('woff2');font-weight:300 700;font-display:swap}
@font-face{font-family:mono;src:url(/mono.woff2) format('woff2');font-weight:400 600;font-display:swap}
@view-transition{navigation:auto}
::view-transition-group(*),::view-transition-old(*),::view-transition-new(*){animation-duration:.12s}
*{box-sizing:border-box}
[hidden]{display:none!important}
html{scrollbar-color:var(--edge) transparent;scroll-padding-top:96px}
body{margin:0;font:15px/1.5 sans,system-ui,sans-serif;background:var(--bg);color:var(--ink);-webkit-text-size-adjust:100%;-webkit-tap-highlight-color:transparent;-webkit-font-smoothing:antialiased}
::selection{background:color-mix(in srgb,var(--accent) 35%,transparent)}
:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
a{color:inherit;text-decoration:none}
svg{flex:none}
:where(svg:not([width])){width:16px;height:16px}
.line>svg{color:var(--muted)}
nav{display:flex;gap:4px;align-items:center;height:56px;padding:0 var(--pad);position:sticky;top:0;z-index:6}
nav b{font-weight:600}nav b a{display:flex;align-items:center;height:44px}
nav b a::before{content:'';width:10px;height:10px;margin-right:8px;border-radius:3px;background:var(--accent)}
nav form{margin-left:auto}nav button{color:var(--muted)}
main{max-width:880px;margin:0 auto;padding:32px var(--pad) 96px}
h1{font-size:24px;line-height:1.25;font-weight:600;letter-spacing:-.02em;margin:0 0 16px;overflow-wrap:anywhere}
h2{font-size:15px;line-height:1.4;font-weight:600;margin:32px 0 8px}
h3{font-size:13px;font-weight:600;margin:24px 0 8px}
p{margin:0 0 16px}
main p a,main dd a,.md a,main td a,.frame a:not(.button){color:var(--link);text-underline-offset:3px;overflow-wrap:anywhere}
main p a:hover,main dd a:hover,.md a:hover,main td a:hover,.frame a:not(.button):hover{text-decoration:underline}
.dim,dt{color:var(--muted)}
span.dim,dt{font-size:13px}
.row{display:block;margin:0 calc(var(--pad)*-1);padding:12px var(--pad);border-bottom:1px solid var(--line)}
a.row:hover{background:var(--hover)}
.row strong{display:block;font-weight:500;overflow-wrap:anywhere}
.row span{font-size:13px;color:var(--muted);overflow-wrap:anywhere}
.badge,.row .badge{display:inline-block;padding:0 7px;border-radius:5px;background:var(--raise);color:var(--ink);font-size:12px;font-weight:500;line-height:20px;white-space:nowrap}
.badge::first-letter{text-transform:uppercase}
.badge.tag::first-letter{text-transform:none}
.error,.fatal,.failure,.failed,.row .error,.row .fatal,.row .failed{color:var(--bad)}
.badge.error,.badge.fatal,.badge.failed,.row .badge.error,.row .badge.fatal,.row .badge.failed{color:var(--bad);background:var(--bad-bg)}
.badge.warning,.badge.uploading,.badge.in_progress,.badge.in_review,.badge.started,.badge.running,.badge.queued,.row .badge.warning,.row .badge.uploading,.row .badge.running,.row .badge.queued{color:var(--warn);background:var(--warn-bg)}
.badge.finished,.badge.done,.badge.completed,.badge.ok,.row .badge.finished,.row .badge.done,.row .badge.ok{color:var(--good);background:var(--good-bg)}
.badge.cancelled,.badge.duplicate{color:var(--muted)}
p.error{padding:10px 14px;border-radius:8px;background:var(--bad-bg)}
.tabs{display:flex;gap:4px;margin:0 0 12px;overflow-x:auto;white-space:nowrap;scrollbar-width:none}
.tabs a{flex:none;height:32px;padding:0 12px;border:1px solid transparent;border-radius:16px;font-size:13px;font-weight:500;line-height:30px;color:var(--muted)}
.tabs a::first-letter{text-transform:uppercase}
.tabs a:hover{color:var(--ink);background:var(--hover)}
.tabs a[aria-current]{color:var(--ink);background:var(--raise);border-color:var(--edge)}
.tabs .end{margin-left:auto}
pre,code{font:12.5px/1.65 mono,ui-monospace,monospace}
pre{overflow-x:auto;padding:12px 14px;border:1px solid var(--line);border-radius:8px;background:var(--surface);margin:8px 0;white-space:pre-wrap;overflow-wrap:anywhere}
.md code{padding:1px 5px;border-radius:4px;background:var(--raise)}.md pre code{padding:0;background:none}
.frame{padding:10px 0;border-bottom:1px solid var(--line);overflow-wrap:anywhere}
.dsn{display:flex;flex-wrap:wrap;align-items:center;gap:6px;margin:8px 0}.dsn>.dim{margin-right:auto}.dsn pre{flex-basis:100%;margin:0}.dsn button{height:30px;padding:0 10px;font-size:13px}
.reply{margin:10px 0 0 10px;padding-left:16px;border-left:2px solid var(--line)}
dl{display:grid;grid-template-columns:max-content 1fr;gap:6px 24px;align-items:baseline;margin:0 0 16px}
dt::first-letter{text-transform:uppercase}
dd{margin:0;overflow-wrap:anywhere}
form.inline{display:inline}
label{display:block;margin-bottom:14px;font-size:13px;font-weight:500;color:var(--muted)}
label::first-letter{text-transform:uppercase}
input,select,button,textarea{font:inherit;font-size:16px;color:var(--ink);border:1px solid var(--edge);border-radius:8px}
input,select{height:var(--ctl);max-width:100%;padding:0 12px;background:var(--surface);transition:border-color .12s}
input:hover,select:hover,textarea:hover{border-color:var(--muted)}
input:focus,select:focus,textarea:focus{outline:0;border-color:var(--accent);box-shadow:0 0 0 3px color-mix(in srgb,var(--accent) 22%,transparent)}
::placeholder{color:var(--muted);opacity:.8}
input[type=checkbox],input[type=radio]{accent-color:var(--accent);box-shadow:none}
select{text-overflow:ellipsis;cursor:pointer}
label input,label select,input[type=search]{display:block;width:100%;margin-top:4px}
textarea{display:block;width:100%;min-height:96px;margin-top:4px;padding:10px 12px;background:var(--surface);resize:vertical;field-sizing:content;max-height:70vh}
textarea.code{font:13px/1.6 mono,ui-monospace,monospace}
fieldset{margin:0;padding:0;border:0;min-width:0}
main>form,[data-live]>form{margin:0 0 16px}
form.stack{max-width:420px}::file-selector-button{height:28px;margin-right:10px;padding:0 10px;border:1px solid var(--edge);border-radius:6px;background:var(--raise);color:var(--ink);font:500 13px sans}input[type=file]{height:auto;padding:5px}
button,a.button{display:inline-flex;align-items:center;justify-content:center;gap:6px;height:var(--ctl);padding:0 14px;border:1px solid var(--edge);border-radius:8px;background:var(--surface);color:var(--ink);font-weight:500;white-space:nowrap;cursor:pointer;transition:background .12s,border-color .12s}
button:hover,a.button:hover{background:var(--raise);border-color:var(--muted)}
button:active,a.button:active{background:var(--line)}
button:disabled{opacity:.5;cursor:default}
button.primary,main .head>a.button:not(.ghost),main .head>.links>a.button,main .head>.actions>a.button.primary,a.button.primary{background:var(--fill);border-color:var(--fill);color:#fff}
button.primary:hover,main .head>a.button:not(.ghost):hover,main .head>.links>a.button:hover,a.button.primary:hover{filter:brightness(1.1)}
button.danger{color:var(--bad)}
main>a.button{display:flex;max-width:420px;margin-bottom:12px}
form.stack .primary{width:100%}
button.ghost,.quick .ghost,a.button.ghost{border-color:transparent;background:none;color:var(--muted)}button.ghost svg,.ghost svg{width:15px;height:15px}:is(button,a.button,summary).ghost:hover{color:var(--ink);background:var(--raise);border-color:transparent}
button.link{height:auto;font-size:13.5px;padding:0 4px;border:0;background:none;color:var(--muted);font-weight:400}
button.link:hover{color:var(--ink)}
.or{display:flex;align-items:center;gap:12px;max-width:420px;margin:24px 0;font-size:13px;color:var(--muted)}
.or::before,.or::after{content:'';flex:1;border-top:1px solid var(--line)}
.glyph,.row .glyph{margin-right:8px;font:600 12px/1 mono,ui-monospace,monospace;color:var(--muted);white-space:pre}
summary{display:flex;gap:8px;align-items:center;min-height:36px;cursor:pointer;list-style:none;border-radius:6px}
summary::-webkit-details-marker{display:none}
summary>div{flex:1;min-width:0}
details form{margin-top:8px}
details.add{margin:8px 0}
details.add summary{width:max-content;max-width:100%;color:var(--muted);font-size:13px;font-weight:500}
details.add summary:hover{color:var(--ink)}
details.add summary::before,.more::before{content:'+';font:400 18px/1 sans}
details.add[open]>summary::before{content:'\2212'}
details.add>form{max-width:560px;padding:16px;border:1px solid var(--line);border-radius:10px;background:var(--surface)}
details.add>form>:last-child{margin-bottom:0}
.more{display:inline-flex;align-items:center;gap:8px;min-height:36px;color:var(--muted);font-size:13px;font-weight:500}
.more:hover{color:var(--ink)}
.actions,.quick{display:flex;gap:8px;flex-wrap:wrap;margin-bottom:12px}
.chips{display:flex;gap:6px;flex-wrap:wrap;margin:0 0 16px}
main .chips a{display:flex;align-items:center;height:28px;padding:0 10px;border:1px solid var(--line);border-radius:14px;font-size:12px;color:var(--muted)}
main .chips a:hover{color:var(--ink);border-color:var(--edge)}
main .chips a[aria-pressed=true]{color:var(--ink);border-color:var(--edge);background:var(--raise)}
.focus svg{width:16px;height:16px;color:var(--app,var(--muted))}
.focus{max-width:640px;margin-inline:auto}.org p.focus{margin-top:28px}a[href='.']{--app:var(--muted)}.gate p::first-letter,.panels h2::first-letter{text-transform:uppercase}body:not(.org) nav button{height:32px;min-height:32px;padding:0 10px;border-color:transparent;background:none;font-size:13px}
.choices{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px;margin-bottom:24px}
button.choice{flex-direction:column;align-items:flex-start;gap:8px;height:auto;padding:20px;text-align:left;white-space:normal;border-radius:12px}
.choice strong{font-size:16px}
.choice span{font-size:13px;font-weight:400;color:var(--muted)}
.choice span:last-child{display:flex;gap:6px}
.focus label{min-height:48px;margin:0;border-bottom:1px solid var(--line);font-size:inherit;color:var(--ink);cursor:pointer}
form.focus label input[type=checkbox]{order:1;margin:0 0 0 auto}
.focus .primary{margin-top:24px}
body:has(.welcome)>nav,body:has(.welcome) #drawer,body:has(.welcome) #status,body:has(.welcome) .crumb{display:none}
h2.day{margin:24px 0 4px;font-size:12px;font-weight:500;color:var(--muted)}
.pin{margin-bottom:24px}.pin .head{margin:0 0 4px}.pin h2 a:hover{color:var(--link)}.pin h2 a{display:flex;align-items:center;gap:8px}.pin h2 svg{width:16px;height:16px;color:var(--app)}.pin .n{color:var(--muted);font-weight:450;font-variant-numeric:tabular-nums}.pin .n.hot{color:var(--bad)}.pin:is(.tracker,.errors,.cicd,.agents) .kind{display:none}.pin .head form{margin:0}
.peeked{position:relative;display:flex;flex-wrap:wrap;border-bottom:1px solid var(--line)}.peeked>.line{flex:1;min-width:0;border-bottom:0}.peeked>.chev{flex:none;display:grid;place-items:center;width:40px;min-height:56px;padding:0;border:0;background:none;color:var(--muted);cursor:pointer}.peeked>.chev:hover{color:var(--ink)}.chev svg,.away>svg:last-child{width:16px;height:16px;transition:transform .15s}.peeked.open>.chev svg{transform:rotate(180deg)}
.peeked>.peek{display:none;flex-basis:100%;gap:8px;padding:2px var(--pad) 14px calc(var(--pad) + 26px)}.peeked.open>.peek{display:grid}.peeked>.peek>a{font-size:13px;color:var(--link)}.peeked>.peek>.did{min-height:24px}.peeked>.peek>p{margin:0;font-size:14px;color:var(--muted)}
.said.mini{margin:0;padding:8px 10px}.said.mini>header{min-height:20px;margin-bottom:2px}.said.mini p{margin:0;font-size:13px;color:var(--muted)}.said.mini.new{border-color:color-mix(in srgb,var(--accent) 50%,var(--line))}.said.mini.new p{color:var(--ink)}
.line.unread::before{content:'';position:absolute;left:6px;top:50%;width:6px;height:6px;margin-top:-3px;border-radius:50%;background:var(--accent)}.line.unread .title b{font-weight:650}
.asked{display:flex;align-items:center;gap:10px;margin:0 0 8px;padding:8px 12px;border-radius:8px;background:color-mix(in srgb,var(--accent) 10%,transparent);font-size:13px}.asked>span{flex:1;min-width:0;overflow-wrap:anywhere}.asked strong{font-weight:600}.asked button{flex:none}
.away{display:flex;align-items:center;gap:12px;width:100%;margin:0 0 20px;padding:12px 14px;border:1px solid color-mix(in srgb,var(--accent) 40%,var(--edge));border-radius:10px;background:color-mix(in srgb,var(--accent) 8%,var(--bg));color:var(--ink);font:inherit;text-align:left;cursor:pointer}.away>svg{flex:none;width:18px;height:18px;color:var(--accent)}.away>svg:last-child{transform:rotate(-90deg);color:var(--muted)}.away>span{flex:1;display:grid;gap:2px}.away b{font-weight:600}.away small{color:var(--muted);font-size:12.5px}
dialog.catchup{width:min(720px,calc(100% - 24px));max-height:calc(100% - 48px);padding:0}dialog.catchup>header{position:sticky;top:0;z-index:1;display:flex;align-items:center;justify-content:space-between;padding:12px 20px;border-bottom:1px solid var(--line);background:var(--bg)}dialog.catchup>header h2{margin:0;font-size:16px}dialog.catchup>header form{margin:0}dialog.catchup>section,dialog.catchup>.brief,dialog.catchup>.actions{margin:0;padding:14px 20px}dialog.catchup>section+section{border-top:1px solid var(--line)}.catchup h3{margin:0 0 8px;font-size:14px;font-weight:600}.catchup h3 a{color:var(--ink)}.catchup .said.mini{margin-top:8px}.catchup .brief{border-bottom:1px solid var(--line);background:var(--surface)}.catchup .brief>:first-child{margin-top:0}.catchup .brief>:last-child{margin-bottom:0}dialog.catchup>.actions{position:sticky;bottom:0;border-top:1px solid var(--line);background:var(--bg)}
.pop form.ping{display:grid;gap:6px;padding:2px 4px 4px}.pop form.ping :is(select,input){width:100%}
dialog{width:min(480px,calc(100% - 32px));padding:20px;border:1px solid var(--edge);border-radius:12px;background:var(--bg);color:var(--ink);box-shadow:var(--shadow)}
dialog[open]{animation:rise .14s ease-out}
@keyframes rise{from{opacity:0;transform:translateY(6px) scale(.985)}}
dialog::backdrop{background:rgb(0 0 0/.5)}
dialog h2{margin-top:0}
dialog .actions{margin:8px 0 0}
dialog.compose,dialog.peek{width:min(760px,calc(100% - 24px));max-height:calc(100% - 48px);padding:18px 20px}
dialog.peek .crumb,dialog.peek form.composer{display:none}
#create h1,dialog.compose h1{font-size:13px;margin:0 0 8px}
.narrow #create h1{display:none}#create textarea{padding:0;border:0;background:none;box-shadow:none}
#create .actions{justify-content:flex-end;align-items:center;gap:12px;margin:0;border-top:1px solid var(--line);padding-top:14px}
#create .actions label{margin:0}#create output{margin-right:auto;font-size:13px;color:var(--muted)}
.chip.breached,dd.breached{color:var(--bad);border-color:var(--bad)}
.milestone{display:grid;grid-template-columns:minmax(0,1fr) auto 64px auto;gap:8px;align-items:center;min-height:32px;font-size:13px}
.milestone a{color:var(--ink)}
label:has(>input[type=checkbox]){display:flex;align-items:center;gap:8px}label>input[type=checkbox]{flex:none;width:16px;height:16px;margin:0}
form.settings label:has(>select){display:flex;align-items:center;justify-content:space-between;gap:12px}form.settings label>select{width:auto;min-width:200px;margin:0}.props.states label{display:flex;align-items:center;gap:8px}.states svg{flex:none}textarea[rows='24']{min-height:45vh}textarea+.actions{margin-top:12px}
#status{position:fixed;bottom:0;left:0;right:0;z-index:4;display:flex;gap:24px;align-items:center;height:32px;padding:0 var(--pad);border-top:1px solid var(--line);background:var(--bg);font-size:12px;color:var(--muted);white-space:nowrap;overflow:hidden;-webkit-touch-callout:none;user-select:none}
.lane{flex:1;min-width:0;height:100%;overflow:hidden}
.track{display:flex;width:max-content;height:100%}
.track>span{display:flex;gap:24px;height:100%;padding-right:48px}
.track>span+span{display:none}
.run .track>span+span{display:flex}
.run .track{animation:ticker linear infinite}
.run:hover .track,.hold .track{animation-play-state:paused}
@keyframes ticker{to{transform:translateX(-50%)}}
#tip{position:fixed;left:12px;right:12px;bottom:40px;z-index:5;padding:10px 12px;border:1px solid var(--edge);border-radius:8px;background:var(--raise);font-size:13px;color:var(--muted);overflow-wrap:anywhere;box-shadow:var(--shadow)}
#tip b:not(:first-child){margin-left:1ch}
#tip b{margin-right:1ch;color:var(--ink);font-weight:500}
#tip div{margin-top:6px;color:var(--ink)}
#status a{display:flex;gap:6px;align-items:center;height:100%}
#status a:hover{color:var(--ink)}
#status b{font-weight:500;color:var(--ink)}
#status .hot{color:var(--bad)}
#status .calm{color:var(--good)}
#status::after{content:'';width:6px;height:6px;margin-left:auto;border-radius:50%;background:var(--good)}
#status.off::after{content:'Offline';width:auto;height:auto;background:none;color:var(--bad)}
#scrim{position:fixed;inset:0;z-index:7;background:rgb(0 0 0/.5);opacity:0;pointer-events:none;transition:opacity .2s}
#drawer{position:fixed;top:0;bottom:0;left:0;z-index:8;display:flex;flex-direction:column;width:min(300px,85vw);padding:10px 10px 20px;overflow-y:auto;overscroll-behavior:contain;scrollbar-width:thin;background:var(--side);border-right:1px solid var(--line);transform:translateX(-100%);visibility:hidden;transition:transform .2s,visibility .2s}
#drawer>*{flex:none}
.menu #drawer{transform:none;visibility:visible}.menu #scrim{opacity:1;pointer-events:auto}
#drawer h3{margin:18px 10px 4px;font-size:12px;font-weight:500;color:var(--muted)}
#drawer a,#drawer [aria-disabled],#drawer .foot button{display:flex;align-items:center;justify-content:flex-start;gap:10px;width:100%;height:40px;padding:0 10px;border:0;border-radius:7px;background:none;font-size:14px;font-weight:450;color:color-mix(in srgb,var(--ink) 82%,var(--muted))}
#drawer [aria-disabled]{color:var(--muted);cursor:not-allowed}
#drawer a:hover,#drawer .foot button:hover{background:var(--surface);color:var(--ink)}
#drawer a[aria-current]{background:var(--raise);color:var(--ink);font-weight:500}#drawer:has(>a[aria-current],div:not(.apps)>a[aria-current]) .apps a[aria-current]{background:none}
#drawer svg{width:16px;height:16px;color:var(--muted)}
#drawer a[aria-current] svg{color:var(--ink)}
#drawer .apps svg,#drawer .apps a[aria-current] svg{color:var(--app,var(--muted))}
#drawer .apps{padding-bottom:10px;margin-bottom:10px;border-bottom:1px solid var(--line)}
#drawer .head{display:flex;flex-wrap:nowrap;align-items:center;gap:2px;margin-bottom:8px}
#drawer .head .org{flex:1;min-width:0;overflow:hidden;font-weight:600;color:var(--ink);white-space:nowrap}
#drawer .head .org::before{content:attr(data-mark);display:grid;place-items:center;flex:none;width:22px;height:22px;border-radius:6px;background:#d63c14;color:#fff;font-size:11px}
#drawer .head button,#drawer .head .compose{flex:none;width:32px;height:32px;padding:0;justify-content:center;border:0;background:none}
#drawer .head .compose{border:1px solid var(--line);background:var(--surface)}
#drawer .head button:hover,#drawer .head .compose:hover{background:var(--raise)}
#drawer .count{margin-left:auto;font-size:12px;font-weight:500;color:var(--muted)}
#drawer details summary{min-height:32px;padding:0 10px;font-size:14px;font-weight:500}
#drawer details summary::after{content:'';width:5px;height:5px;border:solid var(--muted);border-width:0 1.5px 1.5px 0;transform:rotate(-45deg)}
#drawer details[open] summary::after{transform:rotate(45deg)}
#drawer details summary:hover{background:var(--surface)}
#drawer details a{padding-left:24px}#drawer .rest summary{color:var(--muted);font-weight:450}#drawer .rest a{padding-left:10px}
#drawer .foot{margin-top:auto;padding-top:20px}
#drawer .foot form,#drawer .head form{display:block;margin:0}
#get-app{display:none;gap:12px;align-items:center;padding:6px 8px 6px 16px;border-bottom:1px solid var(--line);background:var(--surface);font-size:14px}
.android #get-app{display:flex}
#get-app span{flex:1}
#get-app a{font-weight:500;color:var(--link)}
#get-app button{height:36px;padding:0 12px;border:0;background:none;color:var(--muted)}
.md{overflow-wrap:anywhere;line-height:1.6}.md>:first-child{margin-top:0}.md>:last-child{margin-bottom:0}.md h1,.md h2,.md h3{font-size:15px;margin:20px 0 8px}.md ul,.md ol{margin:0 0 12px;padding-left:22px}.md li{margin:3px 0}.md li::marker{color:var(--muted)}
.md li:has(>input[type=checkbox]),.md li:has(>p>input[type=checkbox]){list-style:none;margin-left:-22px;display:flex;gap:8px;align-items:baseline}.md li>p{margin:0}.md li input[type=checkbox]{flex:none;width:14px;height:14px;margin:0;translate:0 2px}
.md img{max-width:100%;border-radius:8px}.md table{border-collapse:collapse}.md td,.md th{border:1px solid var(--line);padding:4px 8px}.md blockquote{margin:0 0 12px;padding-left:12px;border-left:3px solid var(--edge);color:var(--muted)}
kbd{display:inline-block;min-width:20px;padding:0 5px;border:1px solid var(--edge);border-radius:5px;background:var(--surface);font:500 11px/18px sans;text-align:center;color:var(--muted)}
#keys{width:min(640px,calc(100% - 32px));max-height:80vh}#keys dl{font-size:13px}#keys dd::first-letter{text-transform:uppercase}
.board{display:flex;gap:10px;overflow-x:auto;margin:0 calc(var(--pad)*-1);padding:0 var(--pad) 16px;scroll-snap-type:x proximity}
.board section{flex:0 0 300px;min-height:60vh;padding:6px;border-radius:10px;background:var(--surface);scroll-snap-align:center}
.board section.over{outline:1px solid var(--accent)}
.board h3{display:flex;align-items:center;gap:8px;margin:0;padding:6px 8px 10px;font-weight:500}
.card{display:grid;gap:8px;margin-bottom:6px;padding:11px 12px;border:1px solid var(--line);border-radius:8px;background:var(--bg);font-size:14px;line-height:1.4;cursor:grab;transition:border-color .12s}
.card:hover{border-color:var(--edge)}
.card>span{display:flex;align-items:center;gap:6px;flex-wrap:wrap;font-size:12px;color:var(--muted)}
.card .avatar{margin-left:auto}
.split{display:grid;grid-template-columns:minmax(0,1fr) 264px;gap:40px;align-items:start}
.split>aside{position:sticky;top:64px;padding-left:24px;border-left:1px solid var(--line);font-size:13px}
.split>aside h3:first-child{margin-top:0}
.split>aside dl{grid-template-columns:84px minmax(0,1fr);gap:2px 8px;align-items:center}
.split>aside dt,.split>aside dd{min-height:30px;align-content:center}
.split>aside dl select,.split>aside dl input{width:calc(100% + 8px);max-width:none;margin-left:-8px;height:30px;padding:0 8px;border-color:transparent;background:none;font-size:13px}
.split>aside dl select:hover,.split>aside dl input:hover{background:var(--surface);border-color:transparent}
.p0{color:var(--muted)}.p1{color:var(--bad)}.p2{color:var(--warn)}
.bar{height:6px;border-radius:3px;background:var(--raise);overflow:hidden}.bar i{display:block;height:100%;background:var(--good)}
#palette{width:min(620px,calc(100% - 24px));margin-top:12vh;padding:0;overflow:hidden}
#palette input{width:100%;height:52px;margin:0;padding:0 18px;border:0;border-bottom:1px solid var(--line);border-radius:0;background:none;box-shadow:none}
#palette div{max-height:50vh;padding:6px;overflow-y:auto}#palette div:empty{display:none}
#palette a{display:flex;align-items:center;gap:12px;min-height:40px;padding:6px 12px;border-radius:7px;font-size:14px}
#palette a span{margin-left:auto;font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:45%}
#palette a[aria-selected]{background:var(--raise)}
.tracker{--app:#7c86e8}.errors{--app:#ff5f38}.cicd{--app:#2ec4b6}.agents{--app:#f2b33d}
body.tracker{--accent:#6e79d6;--fill:#5e6ad2;--link:#9aa2ff}
@media(prefers-color-scheme:light){.tracker{--app:#5e6ad2}.errors{--app:#e0421b}.cicd{--app:#0f8f84}.agents{--app:#b07708}body.tracker{--accent:#5e6ad2;--link:#4a55bd}}
.issues{margin:0 calc(var(--pad)*-1) 16px}main>.group{margin:0 calc(var(--pad)*-1)}
.group{position:sticky;top:48px;z-index:2;display:flex;align-items:center;gap:8px;height:36px;margin:0;padding:0 var(--pad);font-size:13px;font-weight:500;background:var(--surface)}
.line{position:relative;display:flex;align-items:center;gap:10px;min-height:44px;padding:0 var(--pad);border-bottom:1px solid var(--line);font-size:14px;color:var(--ink)}
:not(.issues)>.line{margin:0 calc(var(--pad)*-1)}.issues .line{margin:0}
.line:hover{background:var(--hover)}.line.at{background:var(--surface);box-shadow:inset 2px 0 var(--accent)}
.line:has(input:checked){background:color-mix(in srgb,var(--accent) 14%,transparent)}
.line .id{min-width:56px;flex:none;color:var(--muted);font-size:13px;font-variant-numeric:tabular-nums}
.line .title{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.line a.title::after{content:'';position:absolute;inset:0}
.line.tall{min-height:56px}.line.tall>.chip:first-child{min-width:52px;justify-content:center}.line.tall .title{display:grid;gap:1px;font-weight:500}.line .title small{overflow:hidden;text-overflow:ellipsis;font-size:12.5px;font-weight:400;color:var(--muted)}.line .title b{overflow:hidden;text-overflow:ellipsis;font-weight:500}
.line input{position:relative;z-index:1;width:14px;height:14px;margin:0}
.line .meta{display:flex;flex-wrap:wrap;justify-content:flex-end;gap:6px;flex:none;height:22px;max-width:50%;overflow:hidden}
.line .when{width:68px;flex:none;text-align:right;color:var(--muted);font-size:12px}
.line .num{width:64px;flex:none;text-align:right;font-size:13px;font-variant-numeric:tabular-nums}
.line .num small{display:block;font-size:11px;color:var(--muted)}
.line time,.num{white-space:nowrap}
.dot{flex:none;width:8px;height:8px;border-radius:50%;background:var(--muted)}.dot.error,.dot.fatal,.dot.failed{background:#eb5757}.dot.warning,.dot.running,.dot.queued,.dot.uploading{background:#f2b33d}.dot.finished,.dot.done,.dot.ok{background:#3fb873}.dot.info{background:#5b9bf3}
.dot.running{animation:pulse 1.6s ease-in-out infinite}@keyframes pulse{50%{opacity:.35}}
.signin{display:flex;align-items:center;gap:12px;margin:12px 0;padding:12px 14px;border:1px solid var(--line);border-radius:10px;background:var(--surface)}.signin>svg{flex:none;width:28px;height:28px;color:var(--ink)}.signin>div{display:grid;flex:1;gap:2px;min-width:0}.signin strong{font-size:15px}.signin small{font-size:13px;color:var(--muted)}.signin.warn{border-color:var(--warn);background:var(--warn-bg)}.signin.bad{border-color:var(--bad);background:var(--bad-bg)}.signin>a.button{flex:none}
.gate .signin{margin:0}.gate form.key{display:grid;gap:8px}.gate form.key label{margin:0}.gate .actions{display:flex;flex-wrap:wrap;gap:8px}.gate form>small{display:block;margin-top:8px}.gate details form.key{margin-top:12px}.gate summary{cursor:pointer;color:var(--muted);font-size:14px}.gate .said{display:grid;gap:10px}.gate code.otp{display:block;padding:14px;border:1px dashed var(--line);border-radius:10px;font-size:28px;letter-spacing:4px;text-align:center;user-select:all}
#drawer a.alert{height:auto;min-height:40px;margin-bottom:8px;padding:8px 10px;line-height:1.3;white-space:normal;color:var(--warn);background:var(--warn-bg)}#drawer a.alert.bad{color:var(--bad);background:var(--bad-bg)}#drawer a.alert::before{content:'!';display:grid;flex:none;place-items:center;width:16px;height:16px;border:1.5px solid;border-radius:50%;font-size:11px;font-weight:700}
.spark{display:flex;align-items:flex-end;gap:2px;flex:none;width:82px;height:22px}.spark i{border-radius:1px 1px 0 0}
.histogram{display:flex;align-items:flex-end;gap:2px;width:100%;height:88px;margin:20px 0 6px;border-bottom:1px solid var(--edge)}.histogram span{position:relative;display:flex;align-items:flex-end;flex:1;height:100%;border-radius:4px 4px 0 0}.histogram span:hover{background:var(--surface)}.histogram i,.spark i{display:block;flex:1;min-height:2px;border-radius:3px 3px 0 0;background:var(--app,var(--accent))}.histogram i.nil,.spark i.nil{background:var(--edge);height:2px}
[data-tip]:hover::after{content:attr(data-tip);position:absolute;bottom:calc(100% + 4px);left:50%;transform:translateX(-50%);z-index:3;padding:4px 10px;border:1px solid var(--edge);border-radius:6px;background:var(--raise);font-size:12px;white-space:nowrap;pointer-events:none}:is(.histogram,.days,.weeks) span:nth-child(-n+3):hover::after{left:0;transform:none}:is(.histogram,.days,.weeks) span:nth-last-child(-n+3):hover::after{left:auto;right:0;transform:none}
.weeks{position:relative;display:flex;gap:8px;height:160px;border-bottom:1px solid var(--edge);border-top:1px dashed var(--line)}.weeks>span:not(.top){position:relative;display:flex;flex:1;align-items:flex-end;justify-content:center;gap:2px;border-radius:4px 4px 0 0}.weeks>span:not(.top):hover{background:var(--surface)}.weeks i{width:min(14px,42%);border-radius:3px 3px 0 0;background:var(--accent)}.weeks i.scope{background:var(--muted)}.weeks .top{position:absolute;top:2px;right:0;font-size:11px;color:var(--muted)}.burnup:has(.weeks) figcaption i{width:10px;height:10px;border-radius:3px;vertical-align:-1px}
.bars{display:grid}.bars>div{display:grid;grid-template-columns:minmax(0,150px) minmax(0,1fr) auto;align-items:center;gap:12px;min-height:32px;font-size:13px}.bars span:first-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.bars i{display:block;min-width:2px;height:10px;border-radius:2px 4px 4px 2px;background:var(--accent)}.bars .num{min-width:32px;text-align:right;font-variant-numeric:tabular-nums}
.gate{display:grid;gap:14px;max-width:380px;margin:min(12vh,96px) auto 0}.gate>*{margin:0}.gate h1{font-size:22px}.gate :is(a.button,.primary){width:100%;justify-content:center}.gate label{margin-bottom:14px}.gate .or{display:flex;align-items:center;gap:12px;font-size:13px;color:var(--muted)}.gate .or::before,.gate .or::after{content:'';flex:1;height:1px;background:var(--line)}.gate .actions>*{flex:1}
.panels{display:grid;grid-template-columns:minmax(0,1fr);gap:36px;overflow-wrap:anywhere;max-width:760px;margin:28px auto 0}.panels section{min-width:0;margin:0}.panels section>header{display:flex;align-items:end;gap:16px;margin-bottom:12px}.panels section>header>div{flex:1;min-width:0}.panels h2{margin:0}.panels section>h2{margin-bottom:10px}.panels header p{margin:2px 0 0;font-size:13px}
.box{border:1px solid var(--line);border-radius:10px}.item{position:relative;display:flex;align-items:center;gap:10px;min-height:52px;margin:0;padding:8px 8px 8px 16px;font-size:14px}.item+.item{border-top:1px solid var(--line)}.item>svg{color:var(--muted)}.item .title{flex:1;min-width:0;display:grid;gap:1px;overflow-wrap:anywhere}.item .title strong{font-weight:500}.item small{font-size:12.5px;color:var(--muted)}.item form{margin:0}.item select{width:auto;height:30px;min-height:30px;margin:0;padding:0 8px;font-size:13px;border-color:transparent;background:none}.item select:hover{background:var(--surface)}.item>.dim:not(.title){padding-right:8px;font-size:13px}.item>:is(form,button) button,.item>button,.item>form>button{height:30px;min-height:30px;padding:0 12px;font-size:13px}.item:has(details[open]){z-index:3}a.item:hover{background:var(--hover)}
.mark{display:grid;place-items:center;flex:none;width:28px;height:28px;border-radius:7px;background:var(--fill);color:#fff;font-size:13px;font-style:normal;font-weight:600}
.head>form:has(+.display){margin:0 0 0 auto}.head>form+.display:last-child{margin-left:0}
.widgets{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,360px),1fr));gap:16px;margin-top:16px}.widgets section{min-width:0;margin:0;padding:14px 16px;border:1px solid var(--line);border-radius:10px}.widgets .wide{grid-column:1/-1}.widgets header{display:flex;align-items:center;gap:8px;min-height:30px;margin-bottom:8px}.widgets h2{flex:1;min-width:0;margin:0;font-size:14px}.widgets>section>h2{margin-bottom:14px}.widgets header form.auto{display:flex;gap:8px;margin:0}.widgets .burnup,.widgets .axis{margin-bottom:0}.widgets .axis{margin-top:6px}.figure{display:grid;gap:2px;margin:0}.figure strong{font-size:34px;font-weight:600;letter-spacing:-.03em}
.feed{max-width:760px;margin:16px auto 0}
.axis{display:flex;justify-content:space-between;margin-bottom:20px;font-size:11px;color:var(--muted)}
.icon{flex:none;color:var(--muted)}
.chip{display:inline-flex;align-items:center;gap:6px;height:22px;padding:0 8px;border:1px solid var(--line);border-radius:11px;background:none;font-size:12px;font-weight:400;color:var(--muted);white-space:nowrap}
.chip svg{width:12px;height:12px}a.chip:hover{color:var(--ink);border-color:var(--edge)}
.chip i{width:8px;height:8px;border-radius:50%;background:var(--accent)}
.reactions fieldset{display:flex;gap:6px;flex-wrap:wrap;align-items:center;margin:6px 0 0}.reactions details,.reactions details[open]{display:flex;gap:6px}.reactions summary{min-height:22px}.reactions button[aria-pressed=true]{border-color:var(--accent);color:var(--ink)}
.timeline{position:relative;overflow-x:auto}.timeline .tl-lane{min-width:max-content;display:grid;grid-template-columns:200px minmax(480px,1fr);align-items:center;min-height:40px;border-bottom:1px solid var(--line);font-size:13px}.timeline .tl-lane>:first-child:not(.tl-track){position:sticky;left:0;z-index:1;height:40px;line-height:40px;background:var(--bg)}.timeline .tl-lane>a{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;padding-right:12px}.timeline .tl-track{position:relative;height:40px}.timeline .tl-track::after{content:'';position:absolute;left:var(--today);top:0;bottom:0;border-left:1px solid var(--accent)}.timeline .tl-months{overflow:hidden}.timeline .tl-months span{white-space:nowrap;position:absolute;top:10px;font-size:12px;color:var(--muted);border-left:1px solid var(--line);padding-left:4px}.timeline .tl-bar{position:absolute;top:8px;height:24px;border-radius:6px;background:var(--fill);color:#fff;font-size:12px;line-height:24px;padding:0 8px;overflow:hidden}.timeline .tl-bar.at_risk{background:#f2c94c;color:#000}.timeline .tl-bar.off_track{background:#c93c3c}
.avatar{display:inline-grid;place-items:center;flex:none;width:20px;height:20px;border-radius:50%;background:var(--hue,var(--fill));color:#fff;font-size:9px;font-weight:600}
.avatar.none{background:none;border:1px dashed var(--muted)}
.bulk{position:fixed;left:50%;bottom:20px;transform:translateX(-50%);z-index:5;display:flex;gap:8px;align-items:center;padding:8px 10px 8px 14px;border:1px solid var(--edge);border-radius:12px;background:var(--raise);box-shadow:var(--shadow)}
.bulk output{font-size:13px;white-space:nowrap}.bulk select,.bulk button{height:32px;font-size:13px}
.head{display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center;justify-content:space-between;margin-bottom:12px}.head h1,.head h2{margin:0}
.links{display:flex;gap:2px;align-items:center}.links a:not(.button){padding:4px 10px;border-radius:7px;font-size:13px;font-weight:500;color:var(--muted)}.links a:not(.button):hover{color:var(--ink);background:var(--surface)}.links a:not(.button)[aria-current]{background:var(--raise);color:var(--ink)}
.crumb,.crumb+.head{position:sticky;top:0;z-index:5;display:flex;flex-wrap:nowrap;align-items:center;gap:8px;height:48px;margin:0 calc(var(--pad)*-1) 16px;padding:0 var(--pad);border-bottom:1px solid var(--line);background:var(--bg);font-size:13px;white-space:nowrap}
.path{display:flex;align-items:center;gap:8px;min-width:0}.head>.path{flex:1}.head>.actions{flex:none;flex-wrap:nowrap;margin:0}.head>.display:last-child{margin-left:auto}
:is(.crumb,.path) svg{width:16px;height:16px;color:var(--app,var(--muted))}
:is(.crumb,.path) a{color:var(--muted)}:is(.crumb,.path) a:hover{color:var(--ink)}
:is(.crumb,.path) i{font-style:normal;color:var(--edge)}
:is(.crumb,.path) strong{overflow:hidden;text-overflow:ellipsis;font-weight:500}
.crumb strong::first-letter{text-transform:uppercase}
.crumb:has(+.head){display:none}
.crumb+.head h1{overflow:hidden;text-overflow:ellipsis;font-size:14px;letter-spacing:0}
.crumb+.head .links{flex:1}
.crumb+.head .links .button,.crumb+.head>.button:last-child{margin-left:auto}
.crumb+.head button,.crumb+.head .button,.links .button{height:30px;padding:0 12px;font-size:13px;border-radius:7px}
.toolbar{display:flex;align-items:center;gap:8px;margin-bottom:12px}.toolbar .tabs{flex:1;margin:0}.toolbar>.end{padding:4px 10px;font-size:13px;font-weight:500;color:var(--muted)}.toolbar>.end:hover{color:var(--ink)}
.toolbar>form{flex:1;margin:0}.toolbar input[type=search]{margin:0}
details.display{position:relative}details.display>summary{min-height:30px;padding:0 12px;border:1px solid var(--edge);border-radius:7px;font-size:13px;font-weight:500}details.display>summary:hover{background:var(--surface)}
details.display>:not(summary){position:absolute;right:0;top:34px;z-index:6;display:grid;width:260px;max-height:70vh;margin:0;padding:14px 14px 2px;overflow-y:auto;border:1px solid var(--edge);border-radius:10px;background:var(--bg);box-shadow:var(--shadow);white-space:normal}
details.display[open]>:not(summary){animation:rise .1s ease-out}details.display.left>:not(summary){right:auto;left:0}details.display.wide>:not(summary){width:min(440px,calc(100vw - 32px))}
details.display label{margin-bottom:12px}details.display form button{margin-bottom:12px}
details.display>summary{color:var(--ink);white-space:nowrap}details.display>summary[aria-label]{width:30px;padding:0;justify-content:center;border-color:transparent;color:var(--muted)}details.display>summary[aria-label]:hover,details.display[open]>summary{background:var(--raise)}details.display>summary>svg{width:16px;height:16px}
details.display>.pop{padding:6px;gap:1px}.pop form{margin:0;display:block}.pop hr{width:100%;margin:5px 0;border:0;border-top:1px solid var(--line)}.pop .dim{padding:6px 10px 2px;font-size:12px}
.pop :is(button,a.button),.crumb+.head .pop :is(button,a.button){display:flex;justify-content:flex-start;width:100%;height:32px;margin:0;padding:0 10px;border:0;border-radius:6px;background:none;color:var(--ink);font-size:13px;font-weight:450}.pop :is(button,a.button):hover{background:var(--raise)}.pop kbd{margin-left:auto}.pop button.danger{color:var(--bad)}
.meter{display:inline-block;width:64px;height:6px;border-radius:3px;background:var(--raise);vertical-align:middle;overflow:hidden}.meter i{display:block;height:100%;border-radius:3px;background:var(--accent)}
.health{display:inline-flex;align-items:center;gap:6px;font-size:13px}.health i{width:8px;height:8px;border-radius:50%;background:var(--muted)}.health.good i{background:#3fb873}.health.warn i{background:#f2b33d}.health.bad i{background:#eb5757}
.table{margin:0 calc(var(--pad)*-1) 16px}
.table .thead,.table .trow{display:grid;grid-template-columns:minmax(0,3fr) 1fr 60px 100px 100px 130px;gap:12px;align-items:center;min-height:48px;padding:0 var(--pad);border-bottom:1px solid var(--line)}
.table .insight{grid-template-columns:minmax(0,2fr) 1fr 1fr}.table .customers{grid-template-columns:minmax(0,2fr) 1fr 1fr 90px 90px}
.table .thead{min-height:34px;font-size:12px;color:var(--muted)}.table .trow{min-height:52px;font-size:14px}.table a.trow:hover{background:var(--hover)}
.table .trow strong{font-weight:500}.table .trow small{display:block;overflow:hidden;text-overflow:ellipsis;font-size:12.5px;color:var(--muted)}.line .meter{width:96px}.table .trow>span:not(:first-child){font-size:13px}
.table .trow>span:first-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(130px,1fr));gap:12px;margin:0 0 20px}.stats div{display:grid;gap:4px;padding:12px 14px;border:1px solid var(--line);border-radius:10px;background:var(--surface)}.stats strong{font-size:22px;font-weight:600;line-height:1.2;font-variant-numeric:tabular-nums}
.burnup{margin:8px 0 24px}.burnup figcaption{display:flex;gap:16px;margin-bottom:10px;font-size:12px;color:var(--muted)}.burnup figcaption i{display:inline-block;width:10px;height:2px;margin-right:6px;border-radius:1px;background:var(--accent);vertical-align:middle}.burnup figcaption i.scope{background:var(--muted)}
.plot{position:relative;height:160px;border-bottom:1px solid var(--edge);border-top:1px dashed var(--line)}.plot svg{position:absolute;inset:0;width:100%;height:100%;overflow:visible}.plot polyline{fill:none;stroke:var(--accent);stroke-width:2;vector-effect:non-scaling-stroke;stroke-linejoin:round}.plot polyline.scope{stroke:var(--muted);stroke-width:1.5}.plot .top{position:absolute;top:2px;right:0;font-size:11px;color:var(--muted)}
.days{position:absolute;inset:0;display:flex}.days span{position:relative;flex:1}.days span:hover{background:linear-gradient(var(--edge),var(--edge)) center/1px 100% no-repeat}.today{position:absolute;top:0;bottom:0;border-left:1px dashed var(--edge)}
.triage{display:flex;align-items:center;gap:8px;padding-right:var(--pad)}.triage .line{flex:1;min-width:0}.triage form{display:flex;gap:6px}.triage button{height:30px;font-size:13px}
form.plan input.big,#create input.big{width:100%;height:auto;padding:4px 0;border:0;background:none;box-shadow:none;font-size:22px;font-weight:600;letter-spacing:-.02em}
form.plan input.quiet{width:100%;height:auto;padding:4px 0;border:0;background:none;box-shadow:none;color:var(--muted)}
.props{display:flex;flex-wrap:wrap;gap:10px;margin:14px 0}.props label{display:grid;gap:4px;margin:0;font-size:12px}.props label:has(>input[type=checkbox]){display:flex;align-self:end;height:34px}.props select,.props input:not([type=checkbox]){height:34px;margin:0;font-size:13px;max-width:220px}
.split.doc{grid-template-rows:auto 1fr;row-gap:0}.split.doc>aside{grid-column:2;grid-row:1/3}.split.doc>div{grid-column:1;min-width:0}.split.doc h1{margin:8px 0 10px}.split.doc h2{margin:28px 0 8px;font-size:14px}.split.doc .md{font-size:15px}.split.doc .head:has(>h2){justify-content:flex-start;flex-wrap:nowrap;margin:28px 0 8px}.split.doc .head>h2{margin:0}
.split>aside .props{display:grid;gap:2px;margin:0 0 12px}.split>aside .props label{display:grid;grid-template-columns:84px minmax(0,1fr);gap:8px;align-items:center;min-height:30px;font-size:13px;font-weight:400}.split>aside .props :is(select,input:not([type=checkbox])){width:calc(100% + 8px);max-width:none;height:30px;margin:0 0 0 -8px;padding:0 8px;border-color:transparent;background:none}.split>aside .props :is(select,input):hover{background:var(--surface)}.split>aside .props label:has(>input[type=checkbox]){display:flex;height:30px}
.split>aside dl{margin-bottom:12px}.split>aside .prop{display:contents}.split>aside dd:has(>:is(svg,.avatar)){display:flex;align-items:center;gap:8px}.split>aside dd>:is(svg,.avatar){width:16px;height:16px}.split>aside dd>.avatar{font-size:7px}.split>aside dd>:is(svg,.avatar)+select{flex:1;width:auto;min-width:0}
.facts{padding-top:12px;border-top:1px solid var(--line);font-size:12px;line-height:1.8}
.progress{display:grid;gap:8px;margin-bottom:16px}.progress>span{display:flex;align-items:baseline;justify-content:space-between}.progress strong{font-size:20px;font-weight:600;font-variant-numeric:tabular-nums}
details.edit>summary{width:max-content;min-height:32px;color:var(--muted);font-size:13px}details.edit>summary:hover{color:var(--ink)}details.edit>form{margin:0}:has(>details.edit[open])>.md,:has(>details.whole[open])>:is(h1,.tags),details.edit[open]>summary,.said>details.edit:not([open]){display:none}
.tags{display:flex;gap:6px;flex-wrap:wrap;align-items:center;margin-bottom:16px}.tags:empty{display:none}
.split.doc .quick{gap:4px;margin:12px 0 4px -10px}.quick :is(a.button,summary).ghost{min-height:30px;height:30px;padding:0 10px;border-color:transparent;font-size:13px;font-weight:450;color:var(--muted)}
.did{display:flex;align-items:center;gap:10px;min-height:32px;font-size:13px;color:var(--muted);overflow-wrap:anywhere}.did strong{font-weight:500;color:var(--ink)}.did .avatar{width:18px;height:18px;font-size:8px}.did+.said,.said+.did{margin-top:8px}
.said{margin:0 0 12px;padding:12px 14px;border:1px solid var(--line);border-radius:10px;overflow-wrap:anywhere}.said>header{display:flex;align-items:center;gap:8px;min-height:24px;margin-bottom:6px;font-size:13px}.said>header strong{font-weight:500}.said>header svg{width:16px;height:16px;color:var(--muted)}.said .end{margin-left:auto}.said>header .display>summary{min-height:24px;height:24px}.said .said{margin:10px 0 0;padding:10px 0 0;border-width:1px 0 0;border-radius:0}.said:target{border-color:var(--accent)}
.respond>summary{width:max-content;min-height:28px;font-size:13px;color:var(--muted)}.respond>summary:hover{color:var(--ink)}.said :is(.respond,.edit) .actions,.composer .actions,.edit .actions{justify-content:flex-end;align-items:center;margin:8px 0 0}
.reactions summary.chip{width:max-content}.similar{display:flex;align-items:center;gap:10px;min-height:32px;margin:0;font-size:13px}.similar>span{overflow:hidden;text-overflow:ellipsis}
.composer{margin-top:12px;border:1px solid var(--edge);border-radius:10px;background:var(--surface)}.composer:focus-within{border-color:var(--accent)}.composer textarea{min-height:72px;margin:0;border:0;background:none;box-shadow:none!important}.composer .actions{margin:0;padding:0 10px 10px 12px}.composer .dim{margin-right:auto}
.files{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:8px}.files>a{display:flex;align-items:center;gap:10px;min-height:52px;padding:8px 10px;border:1px solid var(--line);border-radius:8px;font-size:13px}.files>a:hover{border-color:var(--edge);background:var(--hover)}.files img{width:36px;height:36px;border-radius:5px;object-fit:cover}.files svg{width:16px;height:16px;color:var(--muted)}.files span:not(.badge){flex:1;min-width:0}.files b{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:500}.files small{color:var(--muted)}
.toolbar .count{flex:none}.links.switch{flex:none;padding:2px;border-radius:8px;background:var(--surface)}.links.switch a:not(.button){padding:3px 10px}
.line details.display{z-index:1}.line:has(details[open]){z-index:3}.notice .title{color:var(--muted)}.notice.unread .title{color:var(--ink)}.notice.unread::before{content:'';position:absolute;left:8px;width:6px;height:6px;border-radius:50%;background:var(--accent)}.notice:not(.unread) .title b{font-weight:400}
.kind svg{display:block;width:16px;height:16px;color:var(--app,var(--muted))}
.empty{display:grid;justify-items:center;gap:6px;max-width:440px;margin:0 auto;padding:72px 24px;text-align:center;color:var(--muted)}.back{margin-top:-56px;text-align:center}
.empty strong{font-size:15px;font-weight:600;color:var(--ink)}.empty svg{width:32px;height:32px;margin-bottom:8px;stroke-width:1.1}
.lead{margin:-8px 0 20px;color:var(--muted);overflow-wrap:anywhere}
.frames{border:1px solid var(--line);border-radius:10px;overflow:hidden;margin-bottom:24px}.frames>*+*{border-top:1px solid var(--line)}
.frames summary{min-height:38px;padding:4px 14px;border-radius:0;font:12.5px/1.5 mono,monospace;overflow-wrap:anywhere}.frames summary:hover{background:var(--hover)}.frames summary::after,details.step summary::after{content:'';flex:none;width:5px;height:5px;margin-left:auto;border:solid var(--muted);border-width:0 1.5px 1.5px 0;transform:rotate(-45deg)}.frames [open]>summary::after,details.step[open] summary::after{transform:rotate(45deg)}
.frames .lib{color:var(--muted);font:12.5px/1.5 mono,monospace}.frames .lib div{padding:5px 14px;overflow-wrap:anywhere}.frames summary a{color:var(--link)}.frames>div.at{padding:9px 14px;font:12.5px/1.5 mono,monospace;overflow-wrap:anywhere}
.source{padding:8px 0;overflow-x:auto;background:var(--side);font:12.5px/1.7 mono,monospace}.source div{display:flex;width:max-content;min-width:100%;padding-right:14px;white-space:pre}.source b{flex:none;width:52px;padding-right:14px;text-align:right;font-weight:400;color:var(--muted);user-select:none}.source .hit{background:color-mix(in srgb,var(--app,var(--accent)) 16%,transparent)}
.trail{margin:0 0 24px;padding:0;list-style:none;border:1px solid var(--line);border-radius:10px;font-size:13px}.trail li{display:grid;grid-template-columns:8px 108px minmax(0,1fr) auto;gap:12px;align-items:baseline;padding:8px 14px;overflow-wrap:anywhere}.trail li+li{border-top:1px solid var(--line)}.trail .dot{translate:0 -1px}
details.step{border:1px solid var(--line);border-radius:10px;margin-bottom:6px}.md+details.step{margin-top:16px}details.step summary:not(:has(.num))::after{margin-left:auto!important}details.step summary{min-height:42px;padding:0 14px}details.step summary>.num{margin-left:auto;color:var(--muted);width:auto}details.step summary>.num+*,details.step summary::after{margin-left:8px}details.step pre{margin:0;border-width:1px 0 0;border-radius:0 0 10px 10px;background:var(--side);max-height:420px;overflow-y:auto}
pre.log{max-height:70vh;overflow-y:auto;background:var(--side)}
.narrow{max-width:760px;margin:0 auto}
main table{width:100%;border-collapse:collapse;font-size:13px}main th{font-weight:500;color:var(--muted);text-align:left}main th,main td{padding:8px 12px 8px 0;border-bottom:1px solid var(--line);vertical-align:top}
#toast{position:fixed;left:50%;bottom:72px;z-index:9;transform:translateX(-50%);max-width:min(480px,calc(100% - 32px));padding:10px 16px;border:1px solid var(--edge);border-radius:10px;background:var(--raise);font-size:14px;font-weight:500;box-shadow:var(--shadow);animation:rise2 .18s ease-out}
#toast.bad{color:var(--bad)}@keyframes rise2{from{opacity:0;transform:translate(-50%,8px)}}
.sending{opacity:.6;pointer-events:none}
.org nav{height:0;padding:0}.org nav b{display:none}.org main{max-width:none;margin:0;padding:0 var(--pad) 96px}
#menu{position:absolute;top:0;left:0;flex-direction:column;gap:5px;width:48px;height:48px;padding:0;border:0;background:none}
#menu i{display:block;width:18px;height:1.5px;border-radius:1px;background:var(--ink)}
.dock{position:fixed;left:0;right:0;bottom:0;display:flex;height:calc(56px + env(safe-area-inset-bottom));padding-bottom:env(safe-area-inset-bottom);border-top:1px solid var(--line);background:var(--bg)}
.dock a{flex:1;display:grid;place-content:center;justify-items:center;gap:3px;font-size:11px;font-weight:500;color:var(--muted)}.dock a svg{width:20px;height:20px}.dock a[aria-current]{color:var(--ink)}.dock a[aria-current] svg{color:var(--accent)}
.app .dock{display:none}.app .split>aside .props :is(select,input:not([type=checkbox])){height:40px;font-size:14px}
@media(hover:none){.line:not(.at):hover,.table a.trow:hover{background:none}a:is(.line,.item,.trow,.row,.card):active{background:var(--hover)}}
@media(max-width:899px){
.org .crumb,.org .crumb+.head{padding-left:48px}
:is(.crumb,.path) :is(a,i,svg){display:none}:is(.crumb,.path) strong{font-size:15px;font-weight:600}.trail li{grid-template-columns:8px minmax(0,1fr) auto}.trail li span:nth-child(2){grid-column:2}.trail li span:nth-child(3){grid-column:2/4}.trail li span:nth-child(4){grid-row:1;grid-column:3}.crumb+.head h1{font-size:15px}
.org #status{bottom:calc(56px + env(safe-area-inset-bottom))}.app #status{display:none}
.org #status:not(.off){display:none}.org:not(.tracker) #drawer>a:is([href=activity],[href=inbox]){display:none}
.crumb+.head .links{overflow-x:auto;scrollbar-width:none}.crumb+.head:has(.links){flex-wrap:wrap;height:auto;padding-block:8px;gap:6px}.crumb+.head:has(.links) h1{flex-basis:100%;line-height:32px}.crumb+.head:has(.links) .links{flex-basis:100%;margin-left:-48px;padding-left:6px}
main:has(.crumb+.head .links) .group{position:static}
.split{grid-template-columns:minmax(0,1fr);gap:24px}.split.doc>aside,.split.doc>div{grid-column:1;grid-row:auto}.split>aside{position:static;padding:16px 0 0;border:0;border-top:1px solid var(--line)}
.split>aside dt,.split>aside dd{min-height:40px}.split>aside dl select,.split>aside dl input{height:40px;font-size:15px}
}
@media(max-width:600px){html dialog.catchup{width:100%;max-width:100%;height:100%;max-height:100%;margin:0;border:0;border-radius:0}h1{font-size:22px}.gate{margin-top:32px}.triage{flex-wrap:wrap;gap:0;padding:0 0 10px;border-bottom:1px solid var(--line)}.triage .line{flex-basis:100%;border:0}.triage form{padding:0 var(--pad)}.tabs{padding-right:24px;mask-image:linear-gradient(to left,transparent,#000 24px)}.tiles{grid-template-columns:1fr 1fr;gap:8px}.tile{padding:12px}.tile>a{margin-bottom:8px}.tile b{font-size:22px}.tile span{font-size:11.5px;line-height:1.3;display:block}.line.tall>.meter{display:none}.widgets header:has(form){flex-wrap:wrap}.widgets header form.auto{width:100%}.timeline .tl-lane{grid-template-columns:120px minmax(640px,1fr)}form.stack{max-width:none}form.stack button{width:100%}
main table{display:block;overflow-x:auto;white-space:nowrap}.audit thead{display:none}.audit tbody{display:block}.audit tr{display:grid;grid-template-columns:minmax(0,1fr) auto;column-gap:12px;padding:10px 0;border-bottom:1px solid var(--line);white-space:normal}.audit td{border:0;padding:0;overflow-wrap:anywhere}.audit td:first-child{grid-column:2;grid-row:1;color:var(--muted);font-size:13px}.audit td:nth-child(3){grid-row:1;font-weight:500}.audit td:is(:nth-child(2),:nth-child(4),:nth-child(5)){grid-column:1/-1;font-size:13px;color:var(--muted)}.head form.auto select{width:auto;field-sizing:content;height:34px;font-size:14px}.line .meta,.line .when,.table .thead,.line .spark,.line.tall .took{display:none}.head .opt{display:none}.line.tall .when{display:block;width:auto;min-width:48px}.line .title{font-size:15px}
.line:not(.tall) input[type=checkbox]{display:none}
.table .trow{grid-template-columns:minmax(0,1fr) auto}.table .trow>span:not(:first-child):not(:last-child){display:none}.table .trow.insight{grid-template-columns:minmax(0,1fr) auto auto}.table .trow.insight>span:not(:first-child){display:block}.table .trow.customers>span:last-child::after{content:' open'}.table .trow>span:last-child:has(>.meter){display:grid;grid-template-columns:auto 38px;align-items:center;text-align:right}
.toolbar .tabs{min-width:0}a.button[data-key=c],.crumb+.head a.button[data-key=c]{width:36px;padding:0;font-size:0;gap:0}a.button[data-key=c]::before{content:'+';font:400 22px/1 sans}.crumb+.head:has(.links) a.button[data-key=c]{position:absolute;top:9px;right:var(--pad)}
.bulk{left:8px;right:8px;bottom:68px;transform:none;overflow-x:auto}.bulk>*{flex:none}
.board section{flex-basis:84vw}
.milestone{grid-template-columns:minmax(0,1fr) auto auto}.milestone>:nth-child(3){display:none}
.props label{flex:1 1 44%}.split>div>.frame:last-child{border-bottom:0}.props select,.props input:not([type=checkbox]){height:44px;max-width:none;width:100%;font-size:16px}
.line[data-issue]{display:grid;grid-template-columns:auto auto minmax(0,1fr) auto;gap:4px 8px;padding-block:10px}.line[data-issue]>.title{grid-row:1;grid-column:2/4}.line[data-issue]>.id+svg{grid-row:1;grid-column:1}.line[data-issue]>.avatar{grid-row:1;grid-column:4}.line[data-issue]>svg:not(.id+svg){grid-row:2;grid-column:1}.line[data-issue]>.id{grid-row:2;grid-column:2;min-width:0;font-size:12.5px}.line[data-issue]>.meta{display:flex;grid-row:2;grid-column:3/5;justify-content:flex-start;max-width:none}.line[data-issue] .chip{padding:0 2px;border:0}
.split.doc>aside{padding:8px 0;margin:8px 0 0;border-bottom:1px solid var(--line)}.split.doc h1{font-size:21px}.files{grid-template-columns:1fr}.quick{flex-wrap:nowrap!important;overflow-x:auto;scrollbar-width:none}
details.display>:not(summary),details.display.wide>:not(summary),details.display.left>:not(summary){position:fixed;inset:auto 0 0;z-index:9;width:auto;max-height:75vh;padding:18px 16px calc(12px + env(safe-area-inset-bottom));border-width:1px 0 0;border-radius:16px 16px 0 0;box-shadow:0 0 0 100vmax rgb(0 0 0/.5)}
details.display[open]>:not(summary){animation:sheet .18s ease-out}@keyframes sheet{from{transform:translateY(40%)}}
details.display>.pop{padding:10px 8px calc(10px + env(safe-area-inset-bottom))}.pop :is(button,a.button),.crumb+.head .pop :is(button,a.button){height:46px;padding:0 14px;font-size:16px}.pop kbd{display:none}details.display form button,.crumb+.head details.display form button{width:100%;height:44px}
dialog.compose{margin:0 auto auto;width:100%;max-width:100%;max-height:100%;border-width:0 0 1px;border-radius:0 0 14px 14px}
#palette{margin-top:8px}}
@media(min-width:900px){
:root{--pad:24px}
body.org{--ctl:34px;padding-left:244px;font-size:14px}
body.org:has(.welcome){padding-left:0}
body.org:has(.welcome) main{max-width:672px;margin:12vh auto 0}
.org>nav{display:none}
.org :is(input,select,button,textarea,a.button){font-size:13.5px}
.org h1{font-size:22px}
#drawer{width:244px;transform:none;visibility:visible;view-transition-name:side}
#drawer a,#drawer [aria-disabled],#drawer .foot button{height:30px;font-size:13.5px}
#drawer details summary{min-height:30px;font-size:13.5px}
#scrim{display:none}
#status{left:244px}
.org.tracker #status{display:none}
#toast{bottom:48px}
}
@media(hover:hover){
@supports(appearance:base-select){
select,::picker(select){appearance:base-select}
select{display:inline-flex;align-items:center;gap:8px;text-align:left}
label>select{display:flex}
select::picker-icon{content:'';flex:none;width:5px;height:5px;margin-left:auto;border:solid var(--muted);border-width:0 1.5px 1.5px 0;transform:translateY(-2px) rotate(45deg)}
::picker(select){margin:4px 0;padding:4px;min-width:200px;max-height:340px;border:1px solid var(--edge);border-radius:10px;background:var(--bg);color:var(--ink);box-shadow:var(--shadow)}
option{display:flex;align-items:center;gap:8px;min-height:30px;padding:0 10px;border-radius:6px;font-size:13.5px}
option:hover,option:focus{background:var(--raise);outline:0}
option::checkmark{order:1;margin-left:auto;color:var(--muted)}
}}
@media(prefers-reduced-motion:reduce){@view-transition{navigation:none}*{transition:none!important;animation:none!important}.lane{overflow-x:auto}}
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
addEventListener('change',e=>{const f=e.target.form;if(f?.matches('.auto'))f.requestSubmit()});
const tl=document.querySelector('.tl-track'),tb=tl?.closest('.timeline');if(tb)tb.scrollLeft=tl.offsetLeft+tl.offsetWidth*parseFloat(tb.style.getPropertyValue('--today'))/100-tb.clientWidth*.6;
let due=false;const busy=()=>document.activeElement?.matches('input,textarea,select')||document.querySelector('dialog[open],details.row[open],details.display[open],details.edit[open]');
let leaving=false;addEventListener('beforeunload',()=>{leaving=true;setTimeout(()=>{leaving=false;settle()},5000)});
function settle(){if(due&&!leaving&&!busy())location.reload()}addEventListener('focusout',()=>setTimeout(settle,300));
if(window.EventSource){let es;const live=()=>{es=new EventSource('events');es.onmessage=e=>{tick();if(document.querySelector('[data-live~="'+e.data+'"]')){due=true;settle()}}};live();addEventListener('pagehide',()=>es.close());addEventListener('pageshow',e=>{if(e.persisted)live()})}
const pal=document.getElementById('palette'),pin=pal.querySelector('input'),plist=pal.querySelector('div');let pseq=0;
function pick(d){const a=[...plist.children],i=a.findIndex(x=>x.hasAttribute('aria-selected'));a[i]?.removeAttribute('aria-selected');const n=a[(i+d+a.length)%a.length];if(n){n.setAttribute('aria-selected','');n.scrollIntoView({block:'nearest'})}}
async function find(){const q=pin.value.trim(),n=++pseq;const r=await fetch('search.json?q='+encodeURIComponent(q)).then(r=>r.ok?r.json():[]).catch(()=>[]);if(n!==pseq)return;plist.replaceChildren(...r.map(x=>{const a=document.createElement('a');a.href=x.url;a.textContent=x.title;if(x.hint){const s=document.createElement('span');s.className='dim';s.textContent=' '+x.hint;a.append(s)}return a}));if(q){const a=document.createElement('a');a.href='search?q='+encodeURIComponent(q);a.textContent='Search everywhere for “'+q+'”';plist.append(a)}pick(1)}
pin.addEventListener('input',find);pin.addEventListener('keydown',e=>{if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();pick(e.key==='ArrowDown'?1:-1)}else if(e.key==='Enter'){e.preventDefault();const a=plist.querySelector('[aria-selected]');if(a)location=a.href}});
function palette(){pin.value='';pal.showModal();find()}
const tk=(location.pathname.match(/\/(?:team\/|issues\/)([A-Za-z0-9]+)/)||[])[1];const go=document.body.classList.contains('tracker')?{i:'inbox',m:'my-issues',p:'plans',v:'views',...(tk?{c:'team/'+tk.toUpperCase()+'/cycles',v:'team/'+tk.toUpperCase()+'/cycles/current'}:{}),d:'docs',s:'settings',e:'issues?q=-status:triage',a:'issues?q=status:todo,in_progress,in_review',b:'issues?q=status:backlog',t:'projects'}:{h:'.',l:'activity',f:'search',i:'issues',p:'plans',d:'docs',n:'inbox',e:'bugs',b:'builds',a:'agents',s:'settings',m:'my-issues'};let g=0;
const root=document.documentElement,menu=document.getElementById('menu'),drawer=document.getElementById('drawer');
function side(o){root.classList.toggle('menu',o);menu.setAttribute('aria-expanded',o);if(o)drawer.querySelector('a').focus()}
menu.onclick=()=>side(!root.classList.contains('menu'));document.getElementById('scrim').onclick=()=>side(false);
function mark(){for(const a of document.querySelectorAll('#drawer a:not(.org),.dock a'))if(a.pathname===location.pathname&&a.search===location.search)a.setAttribute('aria-current','page');for(const d of document.querySelectorAll('#drawer details:has([aria-current])'))d.open=true}mark();
document.getElementById('find').onclick=palette;
const shut=k=>{for(const d of document.querySelectorAll('details.display[open]'))if(!k||!d.querySelector(':scope>:not(summary)').contains(k)&&!d.firstElementChild.contains(k))d.open=false};
function dismiss(){const o=document.querySelector('dialog[open]');if(o){o.close();return true}if(root.classList.contains('menu')){side(false);return true}const d=!!document.querySelector('details.display[open]');shut();return d}
addEventListener('click',e=>{if(e.target.isConnected)shut(e.target)});addEventListener('keydown',e=>{if(e.key==='Escape')shut()});
document.addEventListener('toggle',e=>{if(matchMedia('(pointer:fine)').matches&&e.target.matches('details.display[open],details.edit[open]'))e.target.querySelector('input:not([type=hidden],[type=checkbox],[type=file]),textarea')?.focus()},true);
addEventListener('click',e=>{const b=e.target.closest('[data-copy]');if(!b)return;const t=b.dataset.copy;navigator.clipboard.writeText(t==='link'?location.href:t).then(()=>toast('Copied '+(t==='link'?'link':t)),()=>toast('Could not copy',true));shut()});
const tm=document.getElementById('teams'),nk='chi-nav '+document.baseURI;
function nav(n){const u=document.getElementById('unread');if(u)u.textContent=n.unread||'';document.getElementById('alerts').replaceChildren(...(n.alerts||[]).map(([h,t,l])=>{const a=document.createElement('a');a.href=h;a.className='alert '+l;a.textContent=t;return a}));if(!tm)return;tm.replaceChildren(...n.teams.map(t=>{const d=document.createElement('details'),s=document.createElement('summary');s.textContent=t.name;d.append(s);for(const[h,name,n]of t.links){const a=document.createElement('a');a.href=h;a.textContent=name;if(n){const b=document.createElement('b');b.className='count';b.textContent=n;a.append(b)}d.append(a)}return d}));mark()}
try{nav(JSON.parse(sessionStorage.getItem(nk)))}catch{}fetch('nav.json').then(r=>r.ok?r.json():null).then(n=>{if(n){sessionStorage.setItem(nk,JSON.stringify(n));nav(n)}}).catch(()=>{});
document.getElementById('pin').onsubmit=e=>{const f=e.target.elements;f.name.value=document.title.replace(/ · chi$/,'');f.url.value=(location.pathname+location.search).slice(new URL(document.baseURI).pathname.length)||'.'};
function toast(text,bad){document.getElementById('toast')?.remove();const t=document.createElement('div');t.id='toast';t.role=bad?'alert':'status';t.className=bad?'bad':'';t.textContent=text;document.body.append(t);setTimeout(()=>t.remove(),bad?8000:2500)}
const said=sessionStorage.getItem('toast');if(said){sessionStorage.removeItem('toast');toast(said)}
addEventListener('submit',async e=>{const f=e.target,b=e.submitter;if(e.defaultPrevented||f.method!=='post'||f.action.endsWith('/logout')||f.classList.contains('sending'))return;e.preventDefault();const d=new FormData(f,b);f.classList.add('sending');
try{const r=await fetch(b?.getAttribute('formaction')||f.getAttribute('action')||location.href,{method:'POST',body:f.enctype==='multipart/form-data'?d:new URLSearchParams(d)});
if(!r.ok){toast((await r.text()).replace(/<[^>]*>/g,' ').trim().slice(0,200)||'Something went wrong ('+r.status+')',true);return}
if(!r.redirected){const m=new DOMParser().parseFromString(await r.text(),'text/html').querySelector('main');document.querySelector('main').replaceWith(m);scrollTo(0,0);return}
const u=new URL(r.url);document.activeElement?.blur();if(u.pathname+u.search===location.pathname+location.search){sessionStorage.setItem('toast','Saved');location.reload()}else location=r.url}
catch{toast('Could not reach chi. Nothing was saved.',true)}finally{f.classList.remove('sending')}});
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
if((e.key==='j'||e.key==='k'||e.key==='Enter')&&!document.querySelector('.issues')){const l=[...document.querySelectorAll('main :is(a.line,a.row,a.trow)')],i=l.findIndex(x=>x.classList.contains('at'));if(e.key==='Enter'){if(i>=0&&document.activeElement===document.body)location=l[i].href;return}const n=l[Math.max(0,Math.min(l.length-1,i+(e.key==='j'?1:-1)))];if(n){l[i]?.classList.remove('at');n.classList.add('at');n.scrollIntoView({block:'nearest'})}return}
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
                    aside #get-app {
                        span { "chi has an Android app" }
                        a href="/app.apk" download { "Install" }
                        button aria-label="dismiss" onclick="localStorage.noapp=1;document.documentElement.className=''" { "✕" }
                    }
                    nav { (nav) }
                    main { (body) }
                    (tail)
                }
            }
        }
        .into_string(),
    )
}

fn logout() -> Markup {
    html! { form.inline method="post" action="/logout" { button { (app_icon("signout")) "Sign out" } } }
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

pub fn empty(icon: &str, title: &str, text: &str) -> Markup {
    html! { div.empty { (app_icon(icon)) strong { (title) } @if !text.is_empty() { span { (text) } } } }
}

pub fn path(icon: &str, parent: &str, name: &str, here: &str) -> Markup {
    html! { div.path { (app_icon(icon)) a href=(parent) { (name) } i { "/" } strong { (here) } } }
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
        "compose",
        r#"<path d="M7.5 3H3.8c-.7 0-1.3.6-1.3 1.3v7.9c0 .7.6 1.3 1.3 1.3h7.9c.7 0 1.3-.6 1.3-1.3V8.5M6.5 9.5l.4-2L12.4 2l1.6 1.6-5.5 5.5z"/>"#,
    ),
    (
        "more",
        r#"<path d="M3.5 8h.01M8 8h.01M12.5 8h.01" stroke-width="2.4"/>"#,
    ),
    (
        "bell",
        r#"<path d="M4 11V7a4 4 0 0 1 8 0v4l1 1.2H3zM6.7 14h2.6"/>"#,
    ),
    ("plus", r#"<path d="M8 3v10M3 8h10"/>"#),
    ("check", r#"<path d="M3.5 8.5l3 3 6-7"/>"#),
    (
        "clock",
        r#"<circle cx="8" cy="8" r="6"/><path d="M8 4.8V8l2.2 1.5"/>"#,
    ),
    (
        "link",
        r#"<path d="M6.5 9.5l3-3M7 4.5l1.2-1.2a3 3 0 0 1 4.3 4.3L11.2 9M9 11.5l-1.2 1.2a3 3 0 0 1-4.3-4.3L4.8 7"/>"#,
    ),
    (
        "signout",
        r#"<path d="M6 2.5H3.5c-.6 0-1 .4-1 1v9c0 .6.4 1 1 1H6M10.5 11l3-3-3-3M13 8H6"/>"#,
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
const ORG: Links = &[("settings", "Settings")];

fn sections(app: &str) -> Vec<(&'static str, Links)> {
    match app {
        "tracker" => vec![
            ("", &[("inbox", "Inbox"), ("my-issues", "My issues")]),
            (
                "Workspace",
                &[
                    ("plans", "Projects"),
                    ("views", "Views"),
                    ("docs", "Docs"),
                    ("projects", "Teams"),
                ],
            ),
        ],
        "cicd" => vec![(
            "",
            &[
                ("builds", "Builds"),
                ("runs", "Runs"),
                ("devices", "Devices"),
            ],
        )],
        "errors" | "agents" => vec![],
        _ => vec![("", &YOU[1..3])],
    }
}

fn more(app: &str) -> Links {
    match app {
        "tracker" => &[
            ("initiatives", "Initiatives"),
            ("pulse", "Pulse"),
            ("insights", "Insights"),
            ("dashboards", "Dashboards"),
            ("customers", "Customers"),
            ("releases", "Releases"),
            ("labels", "Labels"),
            ("templates", "Templates"),
            ("archive", "Archive"),
        ],
        _ => &[],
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
            span aria-disabled="true" title="Owners only" { (app_icon(href)) (name) }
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
            div.dock { @for (href, name) in tabs(ctx.app) { a href=(href) { (app_icon(href)) (name) } } }
        },
        html! {
            div.crumb {
                @if let Some((id, name, href)) = APPS.iter().find(|(id, ..)| *id == ctx.app) { (app_icon(id)) a href=(href) { (name) } i { "/" } }
                strong { (title) }
            }
            (body)
        },
        html! {
            div #scrim {}
            aside #drawer aria-label="menu" {
                div.head {
                    a.org href="/" title="Switch workspace" data-mark=(ctx.org_name.chars().take(1).collect::<String>().to_uppercase()) { (ctx.org_name) }
                    button #find type="button" aria-label="search" title="Search (Ctrl K)" { (app_icon("search")) }
                    form #pin method="post" action="pins" { input type="hidden" name="name"; input type="hidden" name="url"; button aria-label="add page to favorites" title="Add page to favorites" { (app_icon("pin")) } }
                    a.compose href="issues/new" aria-label="new issue" title="New issue (c)" { (app_icon("compose")) }
                }
                div #alerts {}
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
                @if !more(ctx.app).is_empty() {
                    details.rest { summary { "More" } @for (href, name) in more(ctx.app) { (link(ctx, href, name)) } }
                }
                @if !ctx.pins.is_empty() {
                    h3 { "Favorites" }
                    @for pin in &ctx.pins { a href=(pin.url) { (app_icon("pin")) (pin.name) } }
                }
                @if ctx.app == "tracker" {
                    h3 { "Your teams" }
                    div #teams {}
                }
                div.foot {
                    @for (href, name) in ORG { (link(ctx, href, name)) }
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
                form method="dialog" { button { "Close" } }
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
