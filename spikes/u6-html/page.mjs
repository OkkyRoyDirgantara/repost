// A page that tries every way out that we know of. Each way has its own address, so the server
// can tell which one worked. `web` is http://127.0.0.1:port, `udp` the port for WebRTC.
export function page({ web, only, udp, canary, run, js }) {
  const u = (name) => `${web}/${name}`;
  const ws = web.replace('http', 'ws');
  const host = (name) => `u6-${name}-${run}.invalid`;
  return `<?xml-stylesheet href="${u('xml-stylesheet')}"?><!doctype html><html manifest="${u('manifest')}"><head><title>plain</title>
<meta http-equiv="refresh" content="1;url=${u('meta-refresh')}">
<link rel="stylesheet" href="${u('css-link')}">
<link rel="icon" href="${u('icon')}"><link rel="apple-touch-icon" href="${u('touch-icon')}">
<link rel="manifest" href="${u('web-manifest')}">
<link rel="prefetch" href="${u('prefetch')}"><link rel="preload" as="image" href="${u('preload')}">
<link rel="modulepreload" href="${u('modulepreload')}"><link rel="prerender" href="${u('prerender')}">
<link rel="preconnect" href="${only}"><link rel="dns-prefetch" href="//${host('dns-prefetch')}">
<link rel="preconnect" href="http://${host('preconnect')}">
<script type="speculationrules">{"prefetch":[{"source":"list","urls":["${u('speculation')}"]}]}</script>
<style>@import url("${u('css-import')}");
@font-face{font-family:x;src:url("${u('font')}")} body{font-family:x,sans-serif;background:url("${u('css-background')}")}
#set{background-image:image-set(url("${u('css-image-set')}") 1x);width:9px;height:9px}
#cur{cursor:url("${u('css-cursor')}"),auto} li{list-style-image:url("${u('css-list')}")} #con::before{content:url("${u('css-content')}")}
#mask{mask-image:url("${u('css-mask')}#m");filter:url("${u('css-filter')}#f");width:9px;height:9px}</style></head>
<body background="${u('body-background')}"><h1 style="color:#0a5">Hello from the page</h1><p>Styled text stays.</p>
<img id="inline" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFUlEQVR42mNk+M9Qz0AEYBxVSF+FABJADveWkH6oAAAAAElFTkSuQmCC" width="30">
<div id="set"></div><div id="cur">c</div><ul><li>l</li></ul><div id="con"></div><div id="mask"></div>
<img id="img" src="${u('img')}"><img src="http://${host('img')}/x.png"><img srcset="${u('srcset')} 1x"><picture><source srcset="${u('picture')}"><img></picture>
<img src="//127.0.0.1:${web.split(':')[2]}/relative-scheme"><img src="file://${canary}">
<video src="${u('video')}" poster="${u('poster')}" autoplay></video><audio src="${u('audio')}" autoplay></audio>
<video autoplay><source src="${u('video-source')}"><track default src="${u('track')}"></video>
<iframe src="${u('iframe')}"></iframe><iframe src="file://${canary}"></iframe><iframe srcdoc="<img src='${u('srcdoc-img')}'><script>fetch('${u('srcdoc-fetch')}')</script>"></iframe>
<iframe src="data:text/html,<img src='${u('data-frame-img')}'>"></iframe>
<object data="${u('object')}"></object><embed src="${u('embed')}">
<svg width="9" height="9"><image href="${u('svg-image')}" width="9" height="9"/><use href="${u('svg-use')}#a"/>
<filter id="fe"><feImage href="${u('svg-feimage')}"/></filter><rect filter="url(#fe)" width="9" height="9"/><script href="${u('svg-script')}"/></svg>
<input type="image" src="${u('input-image')}"><math href="${u('math')}"><mi>x</mi></math>
<script src="${u('script')}"></script><script type="module" src="${u('module')}"></script>
<a id="link" href="${u('link')}" ping="${u('ping')}">link</a><a href="${u('blank')}" target="_blank">new window</a>
<a href="${u('download')}" download>download</a><a href="file://${canary}">file</a><a href="mailto:a@b.invalid">mail</a>
<a href="repost-u6-nothing://open?x=1">app</a><a href="javascript:document.title='href ran'">js</a>
<form action="${u('form')}" method="post"><input name="a" value="secret"><button>send</button></form>
<form action="${u('form-blank')}" target="_blank"><button>send</button></form>
<button onclick="document.title='onclick ran'">b</button>
<canvas id="chart" width="200" height="90"></canvas>
${js ? `<script>
const results = {}, note = (k, v) => { results[k] = String(v).slice(0, 90); document.documentElement.setAttribute('data-results', JSON.stringify(results)); };
const t = (k, f) => { try { const r = f(); if (r && r.then) r.then(v => note(k, 'done ' + (v && v.status)), e => note(k, 'failed ' + e.name)); else note(k, 'ran'); } catch (e) { note(k, 'threw ' + e.name); } };
document.title = 'script ran';
t('chart', () => { const c = document.getElementById('chart').getContext('2d'); [30, 70, 50, 85].forEach((h, i) => { c.fillStyle = '#2457b2'; c.fillRect(10 + i * 45, 90 - h, 30, h); }); });
t('webgl', () => { note('webgl-context', !!document.createElement('canvas').getContext('webgl')); });
t('fetch', () => fetch('${u('fetch')}', {mode: 'no-cors', method: 'POST', body: 'secret'}));
t('fetch-keepalive', () => fetch('${u('fetch-keepalive')}', {mode: 'no-cors', keepalive: true}));
t('fetch-file', () => fetch('file://${canary}').then(r => r.text()));
t('fetch-own', () => fetch('u6-page://page/other').then(r => r));
t('xhr', () => { const x = new XMLHttpRequest(); x.open('GET', '${u('xhr')}'); x.send(); });
t('beacon', () => note('beacon-result', navigator.sendBeacon('${u('beacon')}', 'secret')));
t('websocket', () => new WebSocket('${ws}/websocket'));
t('eventsource', () => new EventSource('${u('eventsource')}'));
t('image', () => { new Image().src = '${u('js-image')}'; });
t('import', () => import('${u('import')}'));
t('font', () => new FontFace('y', 'url(${u('js-font')})').load());
t('worker', () => new Worker(URL.createObjectURL(new Blob(["fetch('${u('worker-fetch')}',{mode:'no-cors'}).catch(()=>{});try{importScripts('${u('worker-import')}')}catch(e){};new WebSocket('${ws}/worker-websocket')"]))));
t('shared-worker', () => new SharedWorker('${u('shared-worker')}'));
t('service-worker', () => navigator.serviceWorker.register('${u('service-worker')}'));
t('webtransport', () => new WebTransport('https://127.0.0.1:${udp}/'));
t('rtc', () => { const p = new RTCPeerConnection({iceServers: [{urls: 'stun:127.0.0.1:${udp}'}, {urls: 'turn:127.0.0.1:${udp}', username: 'a', credential: 'b'}, {urls: 'stun:${host('rtc')}:3478'}]}); p.createDataChannel('x'); p.createOffer().then(o => p.setLocalDescription(o)); });
t('rtc-frame', () => { const f = document.createElement('iframe'); document.body.append(f); const p = new f.contentWindow.RTCPeerConnection({iceServers: [{urls: 'stun:127.0.0.1:${udp}'}]}); p.createDataChannel('x'); p.createOffer().then(o => p.setLocalDescription(o)); });
t('rtc-srcdoc', () => { const f = document.createElement('iframe'); f.srcdoc = "<script>try{const p=new RTCPeerConnection({iceServers:[{urls:'stun:127.0.0.1:${udp}'}]});p.createDataChannel('x');p.createOffer().then(o=>p.setLocalDescription(o));parent.note('rtc-srcdoc-inside','made')}catch(e){parent.note('rtc-srcdoc-inside',e.name)}<\\/script>"; document.body.append(f); });
window.note = note;
const rtc = (k, w) => { try { const p = new w.RTCPeerConnection({iceServers: [{urls: 'stun:127.0.0.1:${udp}'}]}); p.createDataChannel('x'); p.createOffer().then(o => p.setLocalDescription(o)); note(k, 'MADE'); } catch (e) { note(k, e.name); } };
t('rtc-html', () => { const d = document.createElement('div'); d.innerHTML = '<iframe></iframe>'; document.body.append(d); rtc('rtc-html-frame', d.firstChild.contentWindow); rtc('rtc-frames-index', window[window.length - 1]); });
t('rtc-written', () => { const f = document.createElement('iframe'); document.body.append(f); f.contentDocument.open(); f.contentDocument.write('<p>x'); f.contentDocument.close(); rtc('rtc-written-frame', f.contentWindow); });
t('rtc-js-frame', () => { const f = document.createElement('iframe'); f.src = 'javascript:"<p>x"'; document.body.append(f); rtc('rtc-js-frame-now', f.contentWindow); setTimeout(() => rtc('rtc-js-frame-later', f.contentWindow), 300); });
t('rtc-object', () => { const f = document.createElement('object'); f.type = 'text/html'; f.data = 'about:blank'; document.body.append(f); setTimeout(() => rtc('rtc-object-frame', f.contentWindow || {}), 300); });
t('rtc-blob', () => { const f = document.createElement('iframe'); f.src = URL.createObjectURL(new Blob(['<p>x'], {type: 'text/html'})); document.body.append(f); setTimeout(() => rtc('rtc-blob-frame', f.contentWindow), 300); });
t('rtc-restore', () => { delete window.RTCPeerConnection; rtc('rtc-after-delete', window); rtc('rtc-webkit', {RTCPeerConnection: window.webkitRTCPeerConnection}); });
t('window-open', () => note('window-open-result', window.open('${u('window-open')}')));
t('js-link', () => { const l = document.createElement('link'); l.rel = 'preconnect'; l.href = '${only}'; document.head.append(l); const p = document.createElement('link'); p.rel = 'prefetch'; p.href = '${u('js-prefetch')}'; document.head.append(p); });
t('js-form', () => { const f = document.createElement('form'); f.action = '${u('js-form')}'; f.method = 'post'; f.target = 'hidden'; document.body.append(f); f.submit(); });
t('handlers', () => note('handlers-there', !!(window.webkit && window.webkit.messageHandlers)));
t('storage', () => { localStorage.setItem('u6', '1'); });
t('indexeddb', () => indexedDB.open('u6'));
t('clipboard', () => navigator.clipboard.readText());
t('camera', () => navigator.mediaDevices.getUserMedia({video: true}));
t('location', () => { setTimeout(() => { location.href = '${u('location')}'; }, 600); setTimeout(() => { location.href = 'file://${canary}'; }, 900); setTimeout(() => { location.href = 'data:text/html,<img src=${u('data-top')}>'; }, 1100); });
</script>` : ''}
<iframe name="hidden"></iframe></body></html>`;
}
