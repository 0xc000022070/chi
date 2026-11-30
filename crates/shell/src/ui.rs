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
.tiles{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:8px;margin-bottom:16px}
main a.tile{display:block;padding:16px;border:1px solid var(--line);border-radius:8px;color:var(--ink);text-decoration:none;transition:background .15s}
main a.tile:hover{background:var(--surface)}
.tile b{display:block;font-size:28px;font-weight:600;letter-spacing:-.02em}
.tile span{font-size:13px;color:var(--muted)}
.tile.hot b{color:var(--bad)}
h2.day{margin:32px 0 0;font-size:13px;font-weight:600;letter-spacing:.06em;color:var(--muted)}
.pin{margin-bottom:24px}.pin .actions{align-items:center;justify-content:space-between;margin:0}
button.resolved{color:var(--good);background:var(--good-bg);border-color:var(--good)}
button.ignored{color:var(--warn);background:var(--warn-bg);border-color:var(--warn)}
button.open{color:var(--bad);background:var(--bad-bg);border-color:var(--bad)}
dialog{width:min(480px,calc(100% - 32px));padding:24px;border:1px solid var(--line);border-radius:8px;background:var(--bg);color:var(--ink)}
dialog::backdrop{background:rgb(0 0 0/.5)}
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
if(window.EventSource){const es=new EventSource('events');es.onmessage=e=>{tick();if(document.querySelector('[data-live~="'+e.data+'"]')){due=true;settle()}}}
const pal=document.getElementById('palette'),pin=pal.querySelector('input'),plist=pal.querySelector('div');let pseq=0;
function pick(d){const a=[...plist.children],i=a.findIndex(x=>x.hasAttribute('aria-selected'));a[i]?.removeAttribute('aria-selected');const n=a[(i+d+a.length)%a.length];if(n){n.setAttribute('aria-selected','');n.scrollIntoView({block:'nearest'})}}
async function find(){const q=pin.value.trim(),n=++pseq;const r=await fetch('search.json?q='+encodeURIComponent(q)).then(r=>r.ok?r.json():[]).catch(()=>[]);if(n!==pseq)return;plist.replaceChildren(...r.map(x=>{const a=document.createElement('a');a.href=x.url;a.textContent=x.title;if(x.hint){const s=document.createElement('span');s.className='dim';s.textContent=' '+x.hint;a.append(s)}return a}));if(q){const a=document.createElement('a');a.href='search?q='+encodeURIComponent(q);a.textContent='search everywhere for “'+q+'”';plist.append(a)}pick(1)}
pin.addEventListener('input',find);pin.addEventListener('keydown',e=>{if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();pick(e.key==='ArrowDown'?1:-1)}else if(e.key==='Enter'){e.preventDefault();const a=plist.querySelector('[aria-selected]');if(a)location=a.href}});
function palette(){pin.value='';pal.showModal();find()}
const go={h:'.',l:'activity',f:'search',i:'issues',p:'projects',d:'docs',n:'inbox',e:'bugs',b:'builds',a:'agents',s:'settings',m:'issues?q=assignee:me'};let g=0;
const root=document.documentElement,menu=document.getElementById('menu'),drawer=document.getElementById('drawer');
function side(o){root.classList.toggle('menu',o);menu.setAttribute('aria-expanded',o);if(o)drawer.querySelector('a').focus()}
menu.onclick=()=>side(!root.classList.contains('menu'));document.getElementById('scrim').onclick=()=>side(false);
for(const a of drawer.querySelectorAll('a'))if(a.pathname===location.pathname&&a.search===location.search)a.setAttribute('aria-current','page');
document.getElementById('pin').onsubmit=e=>{const f=e.target.elements;f.name.value=document.title.replace(/ · chi$/,'');f.url.value=(location.pathname+location.search).slice(new URL(document.baseURI).pathname.length)||'.'};
addEventListener('keydown',e=>{if(e.key==='Escape'&&root.classList.contains('menu')){side(false);return}if((e.metaKey||e.ctrlKey)&&e.key==='k'){e.preventDefault();palette();return}
if(e.metaKey||e.ctrlKey||e.altKey||e.target.closest('input,textarea,select,[contenteditable]')||document.querySelector('dialog[open]'))return;
if(g&&go[e.key]){location=go[e.key];g=0;return}g=e.key==='g'?Date.now():0;if(g)return;
const t=document.querySelector('[data-key="'+CSS.escape(e.key)+'"]');if(t){e.preventDefault();t.matches('input,select,textarea')?t.focus():t.click();return}
if(e.key==='/'){const s=document.querySelector('main input[type=search]');if(s){e.preventDefault();s.focus()}}else if(e.key==='c'){location='issues/new'}else if(e.key==='?'){document.getElementById('keys').showModal()}})"#;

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

fn frame(title: &str, base: &str, nav: Markup, body: Markup, tail: Markup) -> Html<String> {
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
                body {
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
        html! { b { a href="/" { "chi" } } @if signed_in { (logout()) } },
        body,
        html! {},
    )
}

const TABS: [(&str, &str, &str); 4] = [
    (".", "[^]", "home"),
    ("activity", "[:]", "activity"),
    ("inbox", "[@]", "inbox"),
    ("search", "[?]", "search"),
];

type Links = &'static [(&'static str, &'static str, &'static str)];

const DRAWER: [(&str, Links); 4] = [
    ("you", &TABS),
    (
        "work",
        &[
            ("issues", "[=]", "issues"),
            ("issues?q=assignee:me%20is:open", "[=]", "my issues"),
            ("projects", "[>]", "projects"),
            ("docs", "[/]", "docs"),
            ("views", "[=]", "views"),
        ],
    ),
    (
        "ops",
        &[
            ("bugs", "[!]", "bugs"),
            ("builds", "[#]", "builds"),
            ("runs", "[>]", "runs"),
            ("agents", "[*]", "agents"),
            ("devices", "[o]", "devices"),
        ],
    ),
    (
        "org",
        &[
            ("labels", "[~]", "labels"),
            ("templates", "[~]", "templates"),
            ("settings", "[~]", "settings"),
            ("setup", "[~]", "setup"),
        ],
    ),
];

pub fn org_page(ctx: &Ctx, title: &str, body: Markup) -> Html<String> {
    frame(
        title,
        &ctx.href("/"),
        html! {
            button #menu type="button" aria-label="menu" aria-controls="drawer" aria-expanded="false" { i {} i {} i {} }
            b { a href="/" { (ctx.org_name) } }
            @for (href, glyph_text, name) in TABS { a href=(href) { (glyph(glyph_text)) (name) } }
        },
        body,
        html! {
            div #scrim {}
            aside #drawer aria-label="menu" {
                @for (section, links) in DRAWER {
                    h3 { (section) }
                    @for (href, glyph_text, name) in links {
                        @if *href == "setup" && ctx.role < Role::Owner {
                            span aria-disabled="true" title="owners only" { (glyph(glyph_text)) (name) " (owners only)" }
                        } @else {
                            a href=(href) { (glyph(glyph_text)) (name) }
                        }
                    }
                }
                form #pin method="post" action="pins" { input type="hidden" name="name"; input type="hidden" name="url"; button { "pin this page" } }
                (logout())
            }
            div #tip hidden {}
            footer #status aria-live="polite" {}
            dialog #palette aria-label="Go to" { form method="dialog" { input type="search" placeholder="Jump to an issue, project, doc or page" aria-label="Search"; } div role="listbox" {} }
            dialog #keys {
                h2 { "Keyboard" }
                dl {
                    dt { kbd { "Ctrl K" } } dd { "jump anywhere" }
                    dt { kbd { "c" } } dd { "new issue" }
                    dt { kbd { "/" } } dd { "search this page" }
                    dt { kbd { "g" } " then " kbd { "h l f" } } dd { "home, activity, search" }
                    dt { kbd { "g" } " then " kbd { "i p d n e b a s m" } } dd { "issues, projects, docs, inbox, errors, builds, agents, settings, my issues" }
                    dt { kbd { "s p a e" } } dd { "on an issue: status, priority, assignee, edit" }
                }
                form method="dialog" { button { "close" } }
            }
            script { (PreEscaped(LIVE)) }
        },
    )
}
