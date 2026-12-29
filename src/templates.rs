use crate::utils::{escape_html, human_bytes, is_streamable_media};

pub fn render_watch_page(
    file_name: &str,
    mime_type: &str,
    size: u64,
    stream_url: &str,
    expires_note: Option<&str>,
) -> String {
    let safe_name = escape_html(file_name);
    let safe_mime = escape_html(mime_type);
    let safe_url = escape_html(stream_url);
    let size_str = human_bytes(size);
    let expiry_html = expires_note
        .map(|n| format!("<div class=\"badge warn\">Expires: {}</div>", escape_html(n)))
        .unwrap_or_else(|| "<div class=\"badge\">Persistent</div>".to_string());

    let player = if mime_type.starts_with("video/") {
        format!(
            r#"<video id="player" controls playsinline preload="metadata" src="{safe_url}">
  <source src="{safe_url}" type="{safe_mime}">
  Your browser does not support HTML5 video playback.
</video>"#
        )
    } else if mime_type.starts_with("audio/") {
        format!(
            r#"<audio id="player" controls preload="metadata" style="width:100%">
  <source src="{safe_url}" type="{safe_mime}">
  Your browser does not support HTML5 audio playback.
</audio>"#
        )
    } else if is_streamable_media(mime_type) {
        format!(r#"<video id="player" controls src="{safe_url}"></video>"#)
    } else {
        r#"<div class="non-media">Preview unavailable for this file type. Use the download button below.</div>"#.to_string()
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>{safe_name} — AuraStream</title>
  <script src="https://telegram.org/js/telegram-web-app.js"></script>
  <style>
    :root {{ color-scheme: dark; --bg:#0b0f17; --card:#141b28; --border:#253147; --fg:#e8eef7; --muted:#97a5bc; --accent:#38bdf8; --accent2:#10b981; }}
    * {{ box-sizing: border-box; }}
    body {{ margin:0; font-family:system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--fg); min-height:100vh; display:flex; align-items:center; justify-content:center; padding:16px; }}
    .card {{ width:100%; max-width:960px; background:var(--card); border:1px solid var(--border); border-radius:16px; overflow:hidden; box-shadow:0 16px 40px rgba(0,0,0,.45); }}
    .header {{ padding:16px 20px; border-bottom:1px solid var(--border); display:flex; flex-wrap:wrap; gap:10px; align-items:center; justify-content:space-between; }}
    .title {{ font-size:1.05rem; font-weight:600; word-break:break-all; }}
    .meta {{ display:flex; flex-wrap:wrap; gap:8px; font-size:0.82rem; color:var(--muted); }}
    .badge {{ padding:3px 10px; border-radius:999px; background:#1e293b; border:1px solid var(--border); color:var(--fg); }}
    .badge.warn {{ color:#fbbf24; border-color:#78350f; background:#271a07; }}
    .stage {{ background:#000; display:flex; align-items:center; justify-content:center; min-height:200px; padding:12px; }}
    video {{ width:100%; max-height:70vh; border-radius:8px; outline:none; }}
    .non-media {{ color:var(--muted); padding:32px; text-align:center; }}
    .actions {{ padding:16px 20px; display:flex; flex-wrap:wrap; gap:10px; border-top:1px solid var(--border); }}
    a.btn, button.btn {{ text-decoration:none; border:1px solid var(--border); background:#1e293b; color:var(--fg); padding:10px 16px; border-radius:10px; font-weight:600; font-size:0.9rem; cursor:pointer; }}
    a.btn.primary {{ background:var(--accent); border-color:var(--accent); color:#04101d; }}
    a.btn.vlc {{ background:var(--accent2); border-color:var(--accent2); color:#052016; }}
    .footer {{ padding:0 20px 14px; color:var(--muted); font-size:0.78rem; }}
  </style>
</head>
<body>
  <div class="card">
    <div class="header">
      <div class="title">{safe_name}</div>
      <div class="meta">
        <span class="badge">{size_str}</span>
        <span class="badge">{safe_mime}</span>
        {expiry_html}
      </div>
    </div>
    <div class="stage">{player}</div>
    <div class="actions">
      <a class="btn primary" href="{safe_url}" download>Download</a>
      <a class="btn vlc" href="vlc://{safe_url}">Open in VLC</a>
      <button class="btn" id="copyBtn" type="button">Copy Stream Link</button>
    </div>
    <div class="footer">Powered by AuraStream (Rust + auragram MTProto engine)</div>
  </div>
  <script>
    if (window.Telegram && window.Telegram.WebApp) {{
      try {{ window.Telegram.WebApp.ready(); window.Telegram.WebApp.expand(); }} catch (_) {{}}
    }}
    const btn = document.getElementById('copyBtn');
    if (btn) {{
      btn.addEventListener('click', async () => {{
        try {{
          await navigator.clipboard.writeText("{safe_url}");
          btn.textContent = 'Copied!';
          setTimeout(() => btn.textContent = 'Copy Stream Link', 1500);
        }} catch (_) {{
          prompt('Stream URL:', "{safe_url}");
        }}
      }});
    }}
  </script>
</body>
</html>"#
    )
}

pub fn render_status_page(initial_json: &str) -> String {
    let safe_json = initial_json.replace("</", "<\\/");
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>AuraStream Status</title>
  <style>
    :root {{
      color-scheme: dark;
      --bg: #050810;
      --surface: rgba(14, 21, 36, 0.72);
      --surface-solid: #0f172a;
      --surface-hover: rgba(24, 34, 56, 0.85);
      --border: rgba(148, 163, 184, 0.14);
      --border-hi: rgba(56, 189, 248, 0.34);
      --fg: #f1f5f9;
      --muted: #8b9bb4;
      --dim: #5f708a;
      --cyan: #38bdf8;
      --indigo: #818cf8;
      --emerald: #34d399;
      --amber: #fbbf24;
      --rose: #fb7185;
      --radius: 18px;
      --shadow: 0 20px 50px -24px rgba(0, 0, 0, 0.85), inset 0 1px 0 rgba(255, 255, 255, 0.05);
    }}
    * {{ box-sizing: border-box; }}
    html, body {{ margin: 0; padding: 0; min-height: 100%; }}
    body {{
      font-family: "Inter", ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
      background:
        radial-gradient(900px 520px at 12% -10%, rgba(56, 189, 248, 0.16), transparent 62%),
        radial-gradient(760px 460px at 92% 4%, rgba(129, 140, 248, 0.16), transparent 60%),
        radial-gradient(700px 500px at 50% 110%, rgba(16, 185, 129, 0.10), transparent 65%),
        var(--bg);
      color: var(--fg);
      padding: 28px 18px 48px;
      -webkit-font-smoothing: antialiased;
    }}
    .noise {{
      position: fixed; inset: 0; pointer-events: none; z-index: 0;
      background-image: linear-gradient(rgba(148,163,184,0.03) 1px, transparent 1px),
                        linear-gradient(90deg, rgba(148,163,184,0.03) 1px, transparent 1px);
      background-size: 48px 48px;
      mask-image: radial-gradient(ellipse at 50% 18%, black 15%, transparent 78%);
    }}
    .wrap {{ position: relative; z-index: 1; max-width: 1140px; margin: 0 auto; }}
    .mono {{ font-family: ui-monospace, "JetBrains Mono", SFMono-Regular, Menlo, Consolas, monospace; font-variant-numeric: tabular-nums; }}
    .tnum {{ font-variant-numeric: tabular-nums; }}

    /* Header */
    .topbar {{
      display: flex; flex-wrap: wrap; gap: 16px; align-items: center; justify-content: space-between;
      padding: 18px 22px; margin-bottom: 18px;
      background: var(--surface); backdrop-filter: blur(18px); -webkit-backdrop-filter: blur(18px);
      border: 1px solid var(--border); border-radius: 22px; box-shadow: var(--shadow);
    }}
    .brand {{ display: flex; align-items: center; gap: 14px; }}
    .logo {{
      width: 46px; height: 46px; border-radius: 14px; position: relative;
      background: linear-gradient(135deg, #0ea5e9 0%, #6366f1 55%, #10b981 100%);
      display: grid; place-items: center; color: #fff;
      box-shadow: 0 10px 30px -6px rgba(56, 189, 248, 0.45), inset 0 1px 0 rgba(255,255,255,0.35);
    }}
    .title-row {{ display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }}
    h1 {{ margin: 0; font-size: 1.28rem; font-weight: 750; letter-spacing: -0.025em; }}
    .ver-chip {{
      font-size: 0.72rem; font-weight: 600; color: var(--cyan);
      padding: 2px 8px; border-radius: 999px;
      background: rgba(56, 189, 248, 0.12); border: 1px solid rgba(56, 189, 248, 0.28);
    }}
    .sub {{ font-size: 0.81rem; color: var(--muted); margin-top: 3px; display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }}
    .sep {{ width: 3px; height: 3px; border-radius: 50%; background: var(--dim); }}
    .controls {{ display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }}
    .pill {{
      display: inline-flex; align-items: center; gap: 8px;
      padding: 7px 13px; border-radius: 999px; font-size: 0.78rem; font-weight: 650;
      letter-spacing: 0.02em; text-transform: uppercase;
      background: rgba(16, 185, 129, 0.12); border: 1px solid rgba(52, 211, 153, 0.34); color: #6ee7b7;
      transition: all 0.25s ease;
    }}
    .pill.warn {{ background: rgba(245, 158, 11, 0.12); border-color: rgba(251, 191, 36, 0.35); color: #fde68a; }}
    .pill.warn .dot {{ background: var(--amber); box-shadow: 0 0 12px var(--amber); }}
    .dot {{
      width: 8px; height: 8px; border-radius: 50%; background: var(--emerald);
      box-shadow: 0 0 12px var(--emerald); animation: pulse 1.9s ease-in-out infinite;
    }}
    @keyframes pulse {{ 0%, 100% {{ opacity: 1; transform: scale(1); }} 50% {{ opacity: 0.45; transform: scale(0.82); }} }}
    button.btn, a.btn {{
      display: inline-flex; align-items: center; gap: 6px;
      border: 1px solid var(--border); background: rgba(15, 23, 42, 0.75); color: var(--fg);
      padding: 8px 13px; border-radius: 11px; font-size: 0.79rem; font-weight: 600;
      cursor: pointer; text-decoration: none; transition: all 0.18s ease;
    }}
    button.btn:hover, a.btn:hover {{ background: var(--surface-hover); border-color: var(--border-hi); transform: translateY(-1px); }}

    /* Cards & Layout */
    .card {{
      background: var(--surface); backdrop-filter: blur(18px); -webkit-backdrop-filter: blur(18px);
      border: 1px solid var(--border); border-radius: var(--radius);
      padding: 18px 20px; box-shadow: var(--shadow);
      transition: border-color 0.2s ease;
    }}
    .card:hover {{ border-color: rgba(148, 163, 184, 0.24); }}
    .kpis {{
      display: grid; gap: 14px;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      margin-bottom: 16px;
    }}
    @media (max-width: 960px) {{ .kpis {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }} }}
    @media (max-width: 520px) {{ .kpis {{ grid-template-columns: 1fr; }} }}

    .kpi-head {{ display: flex; align-items: center; justify-content: space-between; margin-bottom: 10px; }}
    .label {{ font-size: 0.73rem; font-weight: 600; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); }}
    .ico {{
      width: 30px; height: 30px; border-radius: 9px; display: grid; place-items: center;
      border: 1px solid var(--border);
    }}
    .ico.em {{ background: rgba(16, 185, 129, 0.12); color: var(--emerald); }}
    .ico.cy {{ background: rgba(56, 189, 248, 0.12); color: var(--cyan); }}
    .ico.in {{ background: rgba(129, 140, 248, 0.12); color: var(--indigo); }}
    .ico.am {{ background: rgba(245, 158, 11, 0.12); color: var(--amber); }}
    .val {{ font-size: 1.85rem; font-weight: 750; letter-spacing: -0.03em; line-height: 1.1; }}
    .unit {{ font-size: 0.9rem; font-weight: 500; color: var(--muted); margin-left: 4px; }}
    .hint {{ font-size: 0.79rem; color: var(--muted); margin-top: 7px; display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }}
    .hint strong {{ color: #cbd5e1; font-weight: 600; }}
    .bar {{
      height: 6px; background: rgba(2, 6, 23, 0.7); border-radius: 999px; overflow: hidden;
      margin-top: 13px; border: 1px solid rgba(148, 163, 184, 0.08);
    }}
    .bar > i {{ display: block; height: 100%; border-radius: 999px; transition: width 0.45s cubic-bezier(.22,1,.36,1); }}

    /* Charts */
    .charts {{ display: grid; gap: 14px; grid-template-columns: 1.15fr 1fr; margin-bottom: 16px; }}
    @media (max-width: 820px) {{ .charts {{ grid-template-columns: 1fr; }} }}
    .section-head {{ display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-bottom: 10px; }}
    .section-title {{ font-size: 0.92rem; font-weight: 680; letter-spacing: -0.01em; display: flex; align-items: center; gap: 8px; margin: 0; }}
    .badge {{
      font-size: 0.72rem; color: var(--muted); padding: 3px 9px; border-radius: 999px;
      background: rgba(15, 23, 42, 0.7); border: 1px solid var(--border);
    }}
    .spark-box {{
      position: relative; border-radius: 12px; padding: 10px 8px 6px;
      background: linear-gradient(180deg, rgba(2, 6, 23, 0.55) 0%, rgba(2, 6, 23, 0.25) 100%);
      border: 1px solid rgba(148, 163, 184, 0.08);
    }}
    .spark {{ width: 100%; height: 112px; display: block; overflow: visible; }}
    .chart-foot {{ display: flex; justify-content: space-between; margin-top: 8px; font-size: 0.75rem; color: var(--dim); }}

    /* Bottom grid */
    .bottom {{ display: grid; gap: 14px; grid-template-columns: 1.45fr 1fr; }}
    @media (max-width: 900px) {{ .bottom {{ grid-template-columns: 1fr; }} }}

    .fleet-grid {{
      display: grid; gap: 10px;
      grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
      margin-top: 4px;
    }}
    .bot-tile {{
      padding: 12px 13px; border-radius: 13px;
      background: rgba(2, 6, 23, 0.42); border: 1px solid rgba(148, 163, 184, 0.1);
      transition: border-color 0.2s ease, background 0.2s ease;
    }}
    .bot-tile.active {{ border-color: rgba(56, 189, 248, 0.36); background: rgba(14, 116, 144, 0.12); }}
    .bot-tile.cooldown {{ border-color: rgba(251, 191, 36, 0.38); background: rgba(120, 53, 15, 0.16); }}
    .bot-top {{ display: flex; align-items: center; justify-content: space-between; gap: 8px; }}
    .bot-name {{ display: flex; align-items: center; gap: 7px; font-size: 0.81rem; font-weight: 600; min-width: 0; }}
    .bot-name span.txt {{ white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
    .status-dot {{ width: 7px; height: 7px; border-radius: 50%; flex: 0 0 auto; background: #475569; }}
    .bot-tile.active .status-dot {{ background: var(--cyan); box-shadow: 0 0 9px var(--cyan); }}
    .bot-tile.cooldown .status-dot {{ background: var(--amber); box-shadow: 0 0 9px var(--amber); }}
    .bot-meta {{ display: flex; justify-content: space-between; align-items: center; font-size: 0.72rem; color: var(--muted); margin-top: 6px; }}
    .load-pill {{
      font-size: 0.72rem; font-weight: 700; padding: 2px 7px; border-radius: 999px;
      background: rgba(148, 163, 184, 0.12); color: #cbd5e1;
    }}
    .bot-tile.active .load-pill {{ background: rgba(56, 189, 248, 0.2); color: #7dd3fc; }}
    .bot-tile.cooldown .load-pill {{ background: rgba(251, 191, 36, 0.2); color: #fde68a; }}

    .stat-list {{ display: flex; flex-direction: column; gap: 2px; }}
    .row {{
      display: flex; align-items: center; justify-content: space-between; gap: 12px;
      padding: 11px 0; border-top: 1px solid rgba(148, 163, 184, 0.09); font-size: 0.85rem;
    }}
    .row:first-of-type {{ border-top: 0; padding-top: 4px; }}
    .row span.k {{ color: var(--muted); }}
    .split-pills {{ display: flex; gap: 6px; flex-wrap: wrap; }}
    .chip {{ padding: 2px 8px; border-radius: 8px; font-size: 0.77rem; font-weight: 600; }}
    .chip.ok {{ background: rgba(16, 185, 129, 0.14); color: #6ee7b7; }}
    .chip.err {{ background: rgba(244, 63, 94, 0.14); color: #fda4af; }}
    .chip.neu {{ background: rgba(148, 163, 184, 0.12); color: #cbd5e1; }}
    .chip.pr {{ background: rgba(129, 140, 248, 0.16); color: #c7d2fe; }}

    .footer {{
      display: flex; flex-wrap: wrap; gap: 10px; justify-content: space-between; align-items: center;
      color: var(--dim); font-size: 0.76rem; margin-top: 20px; padding: 0 4px;
    }}
  </style>
</head>
<body>
  <div class="noise"></div>
  <div class="wrap">
    <header class="topbar">
      <div class="brand">
        <div class="logo" aria-hidden="true">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M13 2 3 14h9l-1 8 10-12h-9l1-8z"/>
          </svg>
        </div>
        <div>
          <div class="title-row">
            <h1>AuraStream</h1>
            <span class="ver-chip mono" id="ver">v0.1.0</span>
          </div>
          <div class="sub">
            <span id="engine">auragram 1.0.2 (Rust)</span>
            <span class="sep"></span>
            <span id="bot" class="mono">@bot</span>
            <span class="sep"></span>
            <span>Mode: <strong id="mode" style="color:#cbd5e1">primary</strong></span>
            <span class="sep"></span>
            <span id="clientsSub" class="mono">0 bots</span>
          </div>
        </div>
      </div>
      <div class="controls">
        <span class="pill" id="statePill"><span class="dot"></span><span id="stateText">running</span></span>
        <button class="btn" id="togglePoll" type="button">Pause</button>
        <a class="btn" href="/api/status" target="_blank" rel="noopener">JSON API ↗</a>
      </div>
    </header>

    <section class="kpis">
      <div class="card">
        <div class="kpi-head">
          <div class="label">Live Bandwidth</div>
          <div class="ico em"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M2 12h4l3-7 4 14 3-7h6"/></svg></div>
        </div>
        <div class="val tnum"><span id="bwMib">0.00</span><span class="unit">MiB/s</span></div>
        <div class="hint"><strong id="bwMbps" class="mono">0.00 Mbps</strong> <span>• Peak</span> <span id="bwPeak" class="mono">0.00 Mbps</span></div>
        <div class="bar"><i id="bwBar" style="width:0%;background:linear-gradient(90deg,#10b981,#38bdf8)"></i></div>
      </div>

      <div class="card">
        <div class="kpi-head">
          <div class="label">Active Streams</div>
          <div class="ico cy"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 3v12"/><path d="m7 10 5 5 5-5"/><path d="M5 20h14"/></svg></div>
        </div>
        <div class="val tnum"><span id="active">0</span><span class="unit">/ <span id="maxStreams">64</span></span></div>
        <div class="hint"><strong id="freePermits" class="mono">64</strong> <span>free •</span> <span id="reqDone" class="mono" style="color:#6ee7b7">0</span><span>ok</span> <span id="reqAbort" class="mono" style="color:#fda4af">0</span><span>abort</span></div>
        <div class="bar"><i id="streamBar" style="width:0%;background:linear-gradient(90deg,#38bdf8,#818cf8)"></i></div>
      </div>

      <div class="card">
        <div class="kpi-head">
          <div class="label">Memory (Combined RSS)</div>
          <div class="ico in"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6"/></svg></div>
        </div>
        <div class="val tnum"><span id="rss">0.0</span><span class="unit">MiB</span></div>
        <div class="hint"><span>Peak:</span> <strong id="peak" class="mono">0.0 MiB</strong> <span>• all</span> <span id="clientsMem">0</span> <span>bots</span></div>
        <div class="bar"><i id="ramBar" style="width:0%;background:linear-gradient(90deg,#34d399,#fbbf24)"></i></div>
      </div>

      <div class="card">
        <div class="kpi-head">
          <div class="label">Traffic &amp; Uptime</div>
          <div class="ico am"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg></div>
        </div>
        <div class="val mono" id="totalServed" style="font-size:1.58rem">0 B</div>
        <div class="hint"><span>Up</span> <strong id="uptime" class="mono">—</strong> <span>•</span> <span id="files" class="mono">0</span> <span>files •</span> <span id="users" class="mono">0</span> <span>users</span></div>
        <div class="bar"><i style="width:100%;background:linear-gradient(90deg,rgba(251,191,36,0.65),rgba(129,140,248,0.55))"></i></div>
      </div>
    </section>

    <section class="charts">
      <div class="card">
        <div class="section-head">
          <h2 class="section-title">Live Bandwidth (Mbps)</h2>
          <span id="bwRange" class="badge mono">0.0–0.0 Mbps</span>
        </div>
        <div class="spark-box">
          <svg class="spark" id="bwSpark" viewBox="0 0 420 112" preserveAspectRatio="none">
            <defs>
              <linearGradient id="bwGrad" x1="0" x2="0" y1="0" y2="1">
                <stop offset="0%" stop-color="#34d399" stop-opacity="0.42"/>
                <stop offset="100%" stop-color="#34d399" stop-opacity="0.01"/>
              </linearGradient>
            </defs>
            <g stroke="rgba(148,163,184,0.10)" stroke-dasharray="3 4" stroke-width="1">
              <line x1="0" y1="28" x2="420" y2="28"/><line x1="0" y1="56" x2="420" y2="56"/><line x1="0" y1="84" x2="420" y2="84"/>
            </g>
            <path id="bwArea" fill="url(#bwGrad)" d=""></path>
            <path id="bwLine" fill="none" stroke="#34d399" stroke-width="2.4" stroke-linejoin="round" stroke-linecap="round" d=""></path>
            <circle id="bwDot" r="3.6" fill="#34d399" stroke="#050810" stroke-width="1.6" cx="0" cy="112" opacity="0"/>
          </svg>
        </div>
        <div class="chart-foot"><span>60s rolling window • 3s smoothed</span><span class="mono">Instant: <span id="bwInstant">0.00</span> Mbps</span></div>
      </div>

      <div class="card">
        <div class="section-head">
          <h2 class="section-title">Live RSS Trend (MiB)</h2>
          <span id="sparkRange" class="badge mono">0.0–0.0 MiB</span>
        </div>
        <div class="spark-box">
          <svg class="spark" id="spark" viewBox="0 0 420 112" preserveAspectRatio="none">
            <defs>
              <linearGradient id="areaGrad" x1="0" x2="0" y1="0" y2="1">
                <stop offset="0%" stop-color="#38bdf8" stop-opacity="0.40"/>
                <stop offset="100%" stop-color="#38bdf8" stop-opacity="0.01"/>
              </linearGradient>
            </defs>
            <g stroke="rgba(148,163,184,0.10)" stroke-dasharray="3 4" stroke-width="1">
              <line x1="0" y1="28" x2="420" y2="28"/><line x1="0" y1="56" x2="420" y2="56"/><line x1="0" y1="84" x2="420" y2="84"/>
            </g>
            <path id="sparkArea" fill="url(#areaGrad)" d=""></path>
            <path id="sparkLine" fill="none" stroke="#38bdf8" stroke-width="2.4" stroke-linejoin="round" stroke-linecap="round" d=""></path>
            <circle id="sparkDot" r="3.6" fill="#38bdf8" stroke="#050810" stroke-width="1.6" cx="0" cy="112" opacity="0"/>
          </svg>
        </div>
        <div class="chart-foot"><span>Process memory (all bots combined)</span><span class="mono">mimalloc allocator</span></div>
      </div>
    </section>

    <section class="bottom">
      <div class="card">
        <div class="section-head">
          <h2 class="section-title">Fleet Client Loads <span class="badge mono" id="fleetBadge">0 active</span></h2>
          <span class="badge">Least-loaded RR</span>
        </div>
        <div class="fleet-grid" id="loadsList"></div>
      </div>

      <div class="card">
        <div class="section-head">
          <h2 class="section-title">Engine &amp; Pools</h2>
          <span class="badge mono" id="updated">—</span>
        </div>
        <div class="stat-list">
          <div class="row">
            <span class="k">Worker Tiers</span>
            <div class="split-pills">
              <span class="chip neu mono">Shared <span id="gateShared">0</span></span>
              <span class="chip pr mono">Premium <span id="gatePrem">0</span></span>
            </div>
          </div>
          <div class="row">
            <span class="k">DC Pool &amp; Timeout</span>
            <strong class="mono"><span id="poolSize">0</span> lanes • <span id="chunkTimeout">0</span>s</strong>
          </div>
          <div class="row">
            <span class="k">Requests</span>
            <div class="split-pills">
              <span class="chip neu mono" id="reqTotal">0</span>
              <span class="chip ok mono"><span id="reqDoneRow">0</span> ok</span>
              <span class="chip err mono"><span id="reqAbortRow">0</span> abort</span>
            </div>
          </div>
          <div class="row">
            <span class="k">Connected Fleet</span>
            <strong class="mono"><span id="clients">0</span> clients</strong>
          </div>
        </div>
        <div class="bar" style="margin-top:16px"><i id="gateBar" style="width:50%;background:linear-gradient(90deg,#38bdf8,#818cf8)"></i></div>
      </div>
    </section>

    <footer class="footer">
      <span>AuraStream • Pure-Rust MTProto streaming powered by <strong style="color:#94a3b8">auragram</strong></span>
      <span class="mono">Non-blocking telemetry • 1.5s refresh</span>
    </footer>
  </div>

  <script>
    const INITIAL = {safe_json};
    const MAX_HIST = 60;
    let bwHist = Array.isArray(INITIAL.bandwidth_history_mbps) ? INITIAL.bandwidth_history_mbps.slice(-MAX_HIST) : [];
    let rssHist = Array.isArray(INITIAL.rss_history_mib) ? INITIAL.rss_history_mib.slice(-MAX_HIST) : [];
    let polling = true;

    function esc(s) {{
      return String(s).replace(/[&<>"']/g, c => ({{"&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;","'":"&#39;"}}[c]));
    }}

    function parseClientLabel(raw) {{
      const m = /^(\S+)\s+@(\S+)\s+\(([^)]+)\)$/.exec(raw);
      if (!m) return {{ slot: raw, handle: raw, meta: 'worker', cooldown: raw.includes('cooldown') }};
      return {{ slot: m[1], handle: '@' + m[2], meta: m[3], cooldown: m[3].includes('cooldown') }};
    }}

    function drawSpark(values, lineId, areaId, dotId, rangeId, unit, padFloor, minSpan) {{
      if (values.length < 1) return;
      const series = values.length === 1 ? [values[0], values[0]] : values;
      const min = Math.min(...series);
      const max = Math.max(...series);
      const lo = padFloor === 0 ? 0 : Math.max(0, min - padFloor);
      const hi = Math.max(lo + minSpan, max + (padFloor === 0 ? Math.max(1, max * 0.14) : padFloor));
      const W = 420, H = 112, pad = 6;
      const denom = Math.max(1, series.length - 1);
      const pts = series.map((v, i) => {{
        const x = (i / denom) * W;
        const y = H - pad - ((v - lo) / (hi - lo)) * (H - pad * 2);
        return [x, y];
      }});
      const d = pts.map((p, i) => (i === 0 ? 'M' : 'L') + p[0].toFixed(1) + ',' + p[1].toFixed(1)).join(' ');
      const last = pts[pts.length - 1];
      document.getElementById(lineId).setAttribute('d', d);
      document.getElementById(areaId).setAttribute('d', d + ` L${{last[0].toFixed(1)}},${{H}} L0,${{H}} Z`);
      const dot = document.getElementById(dotId);
      dot.setAttribute('cx', last[0].toFixed(1));
      dot.setAttribute('cy', last[1].toFixed(1));
      dot.setAttribute('opacity', '1');
      document.getElementById(rangeId).textContent = `${{min.toFixed(1)}}–${{max.toFixed(1)}} ${{unit}}`;
    }}

    function setPill(text, warn) {{
      const pill = document.getElementById('statePill');
      document.getElementById('stateText').textContent = text;
      pill.classList.toggle('warn', !!warn);
    }}

    function render(d, fromPoll) {{
      const totalPermits = (d.active_streams || 0) + (d.available_stream_permits || 0) || 1;
      document.getElementById('ver').textContent = 'v' + (d.version || '');
      document.getElementById('engine').textContent = d.engine || '';
      document.getElementById('bot').textContent = d.telegram_bot || '';
      document.getElementById('mode').textContent = d.mode || '';
      setPill(d.server_status || 'running', false);

      const nClients = d.connected_clients ?? 0;
      document.getElementById('clients').textContent = nClients;
      document.getElementById('clientsSub').textContent = nClients + ' bots';
      document.getElementById('clientsMem').textContent = nClients;

      const bwMib = Number(d.bandwidth_mib_s || 0);
      const bwMbps = Number(d.bandwidth_mbps || 0);
      const bwPeak = Math.max(Number(d.peak_bandwidth_mbps || 0), bwMbps);
      document.getElementById('bwMib').textContent = bwMib.toFixed(2);
      document.getElementById('bwMbps').textContent = bwMbps.toFixed(2) + ' Mbps';
      document.getElementById('bwPeak').textContent = bwPeak.toFixed(2) + ' Mbps';
      document.getElementById('bwInstant').textContent = Number(d.instant_bandwidth_mbps || 0).toFixed(2);
      document.getElementById('bwBar').style.width = (bwPeak > 0 ? Math.min(100, (bwMbps / bwPeak) * 100) : 0) + '%';

      document.getElementById('active').textContent = d.active_streams ?? 0;
      document.getElementById('maxStreams').textContent = totalPermits;
      document.getElementById('freePermits').textContent = d.available_stream_permits ?? 0;
      document.getElementById('streamBar').style.width = Math.min(100, ((d.active_streams || 0) / totalPermits) * 100) + '%';

      const reqTotal = d.total_requests ?? 0;
      const reqDone = d.completed_requests ?? 0;
      const reqAbort = d.aborted_requests ?? 0;
      document.getElementById('reqTotal').textContent = reqTotal + ' total';
      document.getElementById('reqDone').textContent = reqDone;
      document.getElementById('reqDoneRow').textContent = reqDone;
      document.getElementById('reqAbort').textContent = reqAbort;
      document.getElementById('reqAbortRow').textContent = reqAbort;

      const rss = Number(d.rss_mib || 0);
      const peak = Number(d.peak_rss_mib || rss);
      document.getElementById('rss').textContent = rss.toFixed(1);
      document.getElementById('peak').textContent = peak.toFixed(1) + ' MiB';
      document.getElementById('ramBar').style.width = (peak > 0 ? Math.min(100, (rss / peak) * 100) : 0) + '%';

      document.getElementById('totalServed').textContent = d.total_served_human || '0 B';
      document.getElementById('uptime').textContent = d.uptime || '—';
      document.getElementById('updated').textContent = new Date().toLocaleTimeString();
      document.getElementById('files').textContent = d.stored_files ?? 0;
      document.getElementById('users').textContent = d.total_users ?? 0;

      const gs = d.gate_shared_chunks || 0;
      const gp = d.gate_premium_chunks || 0;
      document.getElementById('gateShared').textContent = gs;
      document.getElementById('gatePrem').textContent = gp;
      document.getElementById('poolSize').textContent = d.pool_size ?? '—';
      document.getElementById('chunkTimeout').textContent = d.chunk_timeout_secs ?? '—';
      document.getElementById('gateBar').style.width = ((gs + gp) > 0 ? (gs / (gs + gp)) * 100 : 0) + '%';

      const loads = Object.entries(d.loads || {{}}).sort((a, b) => a[0].localeCompare(b[0], undefined, {{ numeric: true }}));
      const maxLoad = Math.max(1, ...loads.map(([, v]) => Number(v)));
      const busyBots = loads.filter(([, v]) => Number(v) > 0).length;
      document.getElementById('fleetBadge').textContent = `${{busyBots}}/${{loads.length}} busy`;
      document.getElementById('loadsList').innerHTML = loads.length
        ? loads.map(([k, v]) => {{
            const load = Number(v);
            const info = parseClientLabel(k);
            const cls = info.cooldown ? 'cooldown' : (load > 0 ? 'active' : '');
            const pct = Math.min(100, (load / maxLoad) * 100);
            const fill = info.cooldown ? 'var(--amber)' : 'linear-gradient(90deg,#38bdf8,#818cf8)';
            return `<div class="bot-tile ${{cls}}">
              <div class="bot-top">
                <div class="bot-name"><span class="status-dot"></span><span class="txt mono">${{esc(info.handle)}}</span></div>
                <span class="load-pill mono">${{load}}</span>
              </div>
              <div class="bot-meta"><span class="mono">${{esc(info.slot)}}</span><span>${{esc(info.meta)}}</span></div>
              <div class="bar" style="margin-top:8px;height:4px"><i style="width:${{pct}}%;background:${{fill}}"></i></div>
            </div>`;
          }}).join('')
        : '<div class="bot-tile"><span style="color:var(--muted);font-size:.82rem">No connected clients</span></div>';

      if (fromPoll && Array.isArray(d.bandwidth_history_mbps)) {{
        bwHist = d.bandwidth_history_mbps.slice(-MAX_HIST);
      }} else if (bwHist.length === 0) {{
        bwHist.push(bwMbps);
      }}
      if (fromPoll && Array.isArray(d.rss_history_mib)) {{
        rssHist = d.rss_history_mib.slice(-MAX_HIST);
      }} else if (rssHist.length === 0) {{
        rssHist.push(rss);
      }}
      drawSpark(bwHist, 'bwLine', 'bwArea', 'bwDot', 'bwRange', 'Mbps', 0, 10);
      drawSpark(rssHist, 'sparkLine', 'sparkArea', 'sparkDot', 'sparkRange', 'MiB', 4, 10);
    }}

    render(INITIAL, false);

    const toggle = document.getElementById('togglePoll');
    let timer = null;
    toggle.addEventListener('click', () => {{
      polling = !polling;
      toggle.textContent = polling ? 'Pause' : 'Resume';
      if (polling && !timer) pollLoop(0);
    }});

    function pollLoop(delayMs) {{
      clearTimeout(timer);
      timer = setTimeout(async () => {{
        timer = null;
        if (!polling) return;
        let nextDelay = 1500;
        const ctrl = new AbortController();
        const abortId = setTimeout(() => ctrl.abort(), 3000);
        try {{
          const res = await fetch('/api/status', {{ cache: 'no-store', signal: ctrl.signal }});
          if (res.ok) {{
            render(await res.json(), true);
          }} else {{
            setPill('busy', true);
            nextDelay = 2500;
          }}
        }} catch (_) {{
          setPill('retrying', true);
          nextDelay = 2500;
        }} finally {{
          clearTimeout(abortId);
        }}
        if (polling) pollLoop(nextDelay);
      }}, delayMs);
    }}

    pollLoop(1500);
  </script>
</body>
</html>"##
    )
}
