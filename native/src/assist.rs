//! What the voice answers by itself, with no AI turn: the time, the weather (Open-Meteo, free, no key), opening apps
//! and sites, and web searches in the browser. Everything else goes to the AI of the person's subscription.

use regex::Regex;
use serde_json::Value;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::Duration,
};

const NO_WINDOW: u32 = 0x0800_0000;

pub struct Local {
    pub say: String,
    /// Opened in the default browser by the caller.
    pub url: Option<String>,
}

fn said(s: impl Into<String>) -> Option<Local> {
    Some(Local { say: s.into(), url: None })
}

fn go(say: impl Into<String>, url: impl Into<String>) -> Option<Local> {
    Some(Local { say: say.into(), url: Some(url.into()) })
}

/// `text` as heard, `t` the same without accents or punctuation (voice::norm). Only clear commands are taken (a
/// verb at the start, or a question about the time or weather), so it is safe even when the AI is in the conversation.
pub fn local(text: &str, t: &str) -> Option<Local> {
    let t = t.strip_prefix("jarvis ").unwrap_or(t);
    if let Some(r) = clock(t) {
        return said(r);
    }
    if let Some(r) = weather_question(t) {
        return said(r);
    }
    if let Some(task) = browser_task(text, t) {
        return said(match start_browser_session(&task) {
            Ok(()) => "Abri o Claude com o Chrome. Vê a janela nova: ele pede-te autorização para o que for preciso.".to_owned(),
            Err(e) => format!("Não consegui abrir o Claude com o Chrome: {e}"),
        });
    }
    if let Some((query, engine)) = search_of(text) {
        let url = format!("{}{}", engine.url, urlenc(&query));
        return go(format!("A pesquisar {query} {}.", engine.in_), url);
    }
    open_command(t)
}

/* ---------- time ---------- */

fn clock(t: &str) -> Option<String> {
    let now = chrono::Local::now();
    if Regex::new(r"\b(que horas|as horas|hora certa)\b").unwrap().is_match(t) {
        use chrono::Timelike;
        let (h, m) = (now.hour(), now.minute());
        return Some(match (h, m) {
            (1, 0) => "É uma hora.".into(),
            (_, 0) => format!("São {h} horas."),
            (1, _) => format!("É uma hora e {m} minutos."),
            _ => format!("São {h} horas e {m} minutos."),
        });
    }
    if Regex::new(r"\b(que dia (e|eh) hoje|em que dia estamos|data de hoje|a data de hoje|que dia e)\b").unwrap().is_match(t) {
        use chrono::Datelike;
        const DIAS: [&str; 7] = ["segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"];
        const MESES: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
        return Some(format!("Hoje é {}, {} de {} de {}.", DIAS[now.weekday().num_days_from_monday() as usize], now.day(), MESES[now.month0() as usize], now.year()));
    }
    None
}

/* ---------- weather ---------- */

fn weather_question(t: &str) -> Option<String> {
    let asks = Regex::new(r"\b(que tempo|como esta o tempo|tempo (faz|vai|esta)|previsao|vai chover|chove|temperatura|meteorolog|esta (frio|calor|a chover)|faz (frio|calor))\b").unwrap();
    if !asks.is_match(t) {
        return None;
    }
    let tomorrow = t.contains("amanha");
    // "em Lisboa", "no Porto", "para Faro": the place goes up to the next time word.
    let place = Regex::new(r"\b(?:em|no|na|de|para|do|da)\s+([a-z][a-z ]*?)(?:\s+(?:hoje|amanha|agora|esta semana|neste momento)|$)").unwrap().captures(t).map(|c| c[1].trim().to_owned()).filter(|p| !matches!(p.as_str(), "tempo" | "hoje" | "amanha" | "chover" | "frio" | "calor"));
    let city = place.unwrap_or_else(|| {
        let c = crate::settings::load().city;
        if c.trim().is_empty() { "Lisboa".to_owned() } else { c.trim().to_owned() }
    });
    Some(weather(&city, tomorrow).unwrap_or_else(|e| format!("Não consegui ver o tempo: {e}")))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).build().into()
}

fn get_json(url: &str, query: &[(&str, &str)]) -> Result<Value, String> {
    let mut req = agent().get(url);
    for (k, v) in query {
        req = req.query(*k, *v);
    }
    let mut r = req.call().map_err(|e| format!("sem ligação ao serviço do tempo ({e})"))?;
    r.body_mut().read_json::<Value>().map_err(|e| format!("resposta inesperada ({e})"))
}

fn weather(city: &str, tomorrow: bool) -> Result<String, String> {
    let g = get_json("https://geocoding-api.open-meteo.com/v1/search", &[("name", city), ("count", "1"), ("language", "pt"), ("format", "json")])?;
    let place = g["results"].get(0).ok_or_else(|| format!("não conheço o sítio \"{city}\""))?;
    let (lat, lon) = (place["latitude"].as_f64().unwrap_or(0.0).to_string(), place["longitude"].as_f64().unwrap_or(0.0).to_string());
    let name = place["name"].as_str().unwrap_or(city);
    let w = get_json(
        "https://api.open-meteo.com/v1/forecast",
        &[
            ("latitude", &lat),
            ("longitude", &lon),
            ("current", "temperature_2m,weather_code"),
            ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max"),
            ("timezone", "auto"),
            ("forecast_days", "2"),
        ],
    )?;
    let day = usize::from(tomorrow);
    let d = &w["daily"];
    let (max, min) = (d["temperature_2m_max"][day].as_f64(), d["temperature_2m_min"][day].as_f64());
    let rain = d["precipitation_probability_max"][day].as_f64();
    let code = if tomorrow { d["weather_code"][day].as_i64() } else { w["current"]["weather_code"].as_i64() }.unwrap_or(-1);
    let mut out = if tomorrow {
        format!("Amanhã em {name}: {}.", wmo(code))
    } else {
        match w["current"]["temperature_2m"].as_f64() {
            Some(now) => format!("Em {name} estão {} graus, {}.", now.round() as i64, wmo(code)),
            None => format!("Em {name}: {}.", wmo(code)),
        }
    };
    if let (Some(max), Some(min)) = (max, min) {
        out += &format!(" Máxima de {} e mínima de {}.", max.round() as i64, min.round() as i64);
    }
    if let Some(r) = rain.filter(|r| *r >= 20.0) {
        out += &format!(" Probabilidade de chuva: {} por cento.", r.round() as i64);
    }
    Ok(out)
}

/// WMO weather code → words.
fn wmo(code: i64) -> &'static str {
    match code {
        0 => "céu limpo",
        1 | 2 => "pouco nublado",
        3 => "nublado",
        45 | 48 => "nevoeiro",
        51..=57 => "chuvisco",
        61..=67 => "chuva",
        71..=77 => "neve",
        80..=82 => "aguaceiros",
        85 | 86 => "aguaceiros de neve",
        95..=99 => "trovoada",
        _ => "tempo variável",
    }
}

/* ---------- Claude in Chrome ---------- */

/// "Pede ao Claude no browser para…", "usa o Chrome para…", or a LinkedIn job with a list/Excel: the task is done by
/// a Claude Code session with Claude in Chrome, which drives the person's own Chrome (their logins) with their own
/// subscription. Returns the task as said.
fn browser_task(text: &str, t: &str) -> Option<String> {
    let lead = Regex::new(r"(?i)^\W*(?:jarvis\W+)?(?:pede ao claude|diz ao claude|usa o claude|usa o chrome|usa o browser|usa o navegador|faz no browser|faz no chrome|no browser|no chrome|navega)\b[\s,:-]*(?:(?:no browser|no chrome|no navegador)\b[\s,:-]*)?(?:para\b[\s,:-]*)?").unwrap();
    let by_prefix = Regex::new(r"^(?:jarvis )?(?:pede ao claude|diz ao claude|usa o claude|usa o chrome|usa o browser|usa o navegador|faz no browser|faz no chrome|no browser|no chrome|navega)\b").unwrap().is_match(t);
    // A job that needs reading pages and writing a list is not a search.
    let list_job = t.contains("linkedin") && (t.contains("lista") || t.contains("excel") || t.contains("folha de calculo"));
    if !by_prefix && !list_job {
        return None;
    }
    let task = lead.replace(text, "").trim().to_owned();
    (task.chars().count() >= 8).then_some(task)
}

fn start_browser_session(task: &str) -> Result<(), String> {
    let home = dirs::home_dir().ok_or("não encontrei a pasta pessoal")?;
    let out = dirs::document_dir().unwrap_or_else(|| home.clone()).join("Jarvis");
    let prompt = format!(
        "{task}\n\nUsa o Claude no Chrome (o meu Chrome, com as minhas sessões). Regras: trabalha a um ritmo humano, poucas páginas de cada vez; se aparecer um login, um captcha ou um aviso do site, pára e diz-me, não tentes contornar. Se for preciso um ficheiro, cria-o em {} (Excel .xlsx, ou .csv se não houver forma de fazer .xlsx), mostra-me a lista antes de gravar e abre-o no fim. Responde em português de Portugal.",
        out.display()
    );
    let file = std::env::temp_dir().join(format!("jarvis-browser-{}.txt", std::process::id()));
    std::fs::write(&file, prompt).map_err(|e| e.to_string())?;
    let script = format!("& '{}' --chrome (Get-Content -Raw -Encoding UTF8 '{}')", crate::brain::claude_exe().display(), file.display());
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    Command::new("powershell.exe").args(["-NoLogo", "-NoExit", "-Command", &script]).current_dir(&home).creation_flags(CREATE_NEW_CONSOLE).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/* ---------- web search ---------- */

struct Engine {
    url: &'static str,
    in_: &'static str,
}

const GOOGLE: Engine = Engine { url: "https://www.google.com/search?q=", in_: "no Google" };

/// "pesquisa receitas de bacalhau", "procura X no youtube", "pesquisa no youtube X" → (X, engine).
fn search_of(text: &str) -> Option<(String, Engine)> {
    let start = Regex::new(r"(?i)^\W*(?:jarvis\W+)?(?:pesquisa|pesquisar|pesquise|procura|procurar|googla|googlar)\b[\s,-]*(?:me\b[\s,-]*)?(.+?)[\s.!?]*$").unwrap();
    let mut q = start.captures(text)?[1].trim().to_owned();
    let mut engine = GOOGLE;
    let sites = "youtube|google|maps|google maps|mapa|mapas|wikipedia|wikip[eé]dia";
    let pick = |name: &str| match name.to_lowercase().replace('é', "e").as_str() {
        "youtube" => Engine { url: "https://www.youtube.com/results?search_query=", in_: "no YouTube" },
        "maps" | "google maps" | "mapa" | "mapas" => Engine { url: "https://www.google.com/maps/search/", in_: "no Google Maps" },
        "wikipedia" => Engine { url: "https://pt.wikipedia.org/w/index.php?search=", in_: "na Wikipédia" },
        _ => GOOGLE,
    };
    let at_end = Regex::new(&format!(r"(?i)\s+(?:no|na|em)\s+({sites})$")).unwrap();
    let at_start = Regex::new(&format!(r"(?i)^(?:no|na|em)\s+({sites})\s+(?:(?:por|sobre)\s+)?")).unwrap();
    if let Some(c) = at_end.captures(&q) {
        engine = pick(&c[1]);
        q = at_end.replace(&q, "").into_owned();
    } else if let Some(c) = at_start.captures(&q) {
        engine = pick(&c[1]);
        q = at_start.replace(&q, "").into_owned();
    }
    let q = Regex::new(r"(?i)^(?:(?:por|sobre|na internet|online)\s+)+").unwrap().replace(&q, "").trim().to_owned();
    (q.chars().count() >= 2).then_some((q, engine))
}

/// Percent-encoding for a query string.
fn urlenc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/* ---------- opening sites and apps ---------- */

const SITES: &[(&str, &str, &str)] = &[
    ("youtube", "https://www.youtube.com", "o YouTube"),
    ("google", "https://www.google.com", "o Google"),
    ("gmail", "https://mail.google.com", "o Gmail"),
    ("google drive", "https://drive.google.com", "o Google Drive"),
    ("drive", "https://drive.google.com", "o Google Drive"),
    ("google maps", "https://www.google.com/maps", "o Google Maps"),
    ("maps", "https://www.google.com/maps", "o Google Maps"),
    ("mapas", "https://www.google.com/maps", "o Google Maps"),
    ("github", "https://github.com", "o GitHub"),
    ("linkedin", "https://www.linkedin.com", "o LinkedIn"),
    ("netflix", "https://www.netflix.com", "a Netflix"),
    ("chatgpt", "https://chatgpt.com", "o ChatGPT"),
    ("claude", "https://claude.ai", "o Claude"),
    ("gemini", "https://gemini.google.com", "o Gemini"),
    ("whatsapp", "https://web.whatsapp.com", "o WhatsApp Web"),
    ("whatsapp web", "https://web.whatsapp.com", "o WhatsApp Web"),
    ("instagram", "https://www.instagram.com", "o Instagram"),
    ("facebook", "https://www.facebook.com", "o Facebook"),
    ("twitter", "https://x.com", "o X"),
    ("amazon", "https://www.amazon.es", "a Amazon"),
    ("wikipedia", "https://pt.wikipedia.org", "a Wikipédia"),
    ("azure devops", "https://dev.azure.com", "o Azure DevOps"),
    ("calendario", "https://calendar.google.com", "o calendário"),
];

/// Apps Windows always has, by the names people say.
const BUILTIN: &[(&str, &str, &str)] = &[
    ("calculadora", "calc.exe", "a calculadora"),
    ("bloco de notas", "notepad.exe", "o Bloco de notas"),
    ("notepad", "notepad.exe", "o Bloco de notas"),
    ("explorador", "explorer.exe", "o Explorador de ficheiros"),
    ("explorador de ficheiros", "explorer.exe", "o Explorador de ficheiros"),
    ("ficheiros", "explorer.exe", "o Explorador de ficheiros"),
    ("gestor de tarefas", "taskmgr.exe", "o Gestor de tarefas"),
    ("paint", "mspaint.exe", "o Paint"),
    ("definicoes", "ms-settings:", "as Definições"),
    ("configuracoes", "ms-settings:", "as Definições"),
];

fn open_command(t: &str) -> Option<Local> {
    let verb = Regex::new(r"^(?:abre|abrir|abra|inicia|arranca|lanca|lancar|corre|vai ao|vai para o|vai para a|vai a|entra no|entra na) (?:me )?(?:(?:o|a|os|as|um|uma) )?(?:(?:meu|minha) )?(?:site (?:do|da|de) )?(.+)$").unwrap();
    let target = verb.captures(t)?[1].trim().to_owned();
    // "abre o 8125" is a board item (the caller's rules), not an app.
    if Regex::new(r"\d{3,}").unwrap().is_match(&target) {
        return None;
    }
    // A written address: "abre o exemplo ponto com", "abre o exemplo pt".
    let target = target.replace(" ponto ", " ");
    if let Some(c) = Regex::new(r"^(?:www )?([a-z0-9-]+(?: [a-z0-9-]+)?) (com|pt|org|net|io|dev|eu|app)$").unwrap().captures(&target) {
        let host = format!("{}.{}", c[1].replace(' ', ""), &c[2]);
        return go(format!("A abrir {host}."), format!("https://{host}"));
    }
    if let Some((_, url, name)) = SITES.iter().find(|(k, ..)| *k == target) {
        return go(format!("A abrir {name}."), *url);
    }
    if let Some((_, exe, name)) = BUILTIN.iter().find(|(k, ..)| *k == target) {
        crate::brain::open(exe);
        return said(format!("A abrir {name}."));
    }
    if let Some((name, path)) = known_folder(&target) {
        crate::brain::open(&path);
        return said(format!("A abrir {name}."));
    }
    // "a pasta X" / "o ficheiro X" is looked for on disk; a bare name is an app first.
    let explicit = Regex::new(r"^(pasta|diretoria|diretorio|ficheiro|documento|folder)( (?:de|do|da|dos|das))? ").unwrap();
    let kind = explicit.captures(&target).map(|c| c[1].to_owned());
    let name = explicit.replace(&target, "").into_owned();
    if kind.is_none() {
        if let Some((app, app_id)) = find_app(&name) {
            let _ = Command::new("explorer.exe").arg(format!("shell:AppsFolder\\{app_id}")).spawn();
            return said(format!("A abrir {app}."));
        }
    }
    let want_file = matches!(kind.as_deref(), Some("ficheiro" | "documento"));
    if let Some((label, path)) = find_on_disk(&name, want_file, kind.is_none()) {
        crate::brain::open(&path);
        return said(format!("A abrir {label}."));
    }
    said(match kind.as_deref() {
        Some(_) => format!("Não encontrei {} chamada {name} nas tuas pastas.", if want_file { "nenhum ficheiro" } else { "nenhuma pasta" }),
        None => format!("Não encontrei nenhuma app, pasta ou ficheiro chamado {target}. Diz o nome como aparece no menu Iniciar, ou pede \"pesquisa {target}\"."),
    })
}

/// The folders people name: Downloads, Documentos, Ambiente de trabalho…, and the projects folder from Definições.
fn known_folder(spoken: &str) -> Option<(String, String)> {
    let spoken = Regex::new(r"^(?:pasta |diretoria |a pasta )?(?:(?:de|do|da|dos|das) )?").unwrap().replace(spoken, "").into_owned();
    let p = |d: Option<std::path::PathBuf>| d.map(|d| d.to_string_lossy().into_owned());
    let (name, path) = match spoken.as_str() {
        "downloads" | "transferencias" | "descargas" => ("as Transferências", p(dirs::download_dir())),
        "documentos" => ("os Documentos", p(dirs::document_dir())),
        "ambiente de trabalho" | "secretaria" | "desktop" | "area de trabalho" => ("o Ambiente de trabalho", p(dirs::desktop_dir())),
        "imagens" | "fotos" | "fotografias" => ("as Imagens", p(dirs::picture_dir())),
        "musica" | "musicas" => ("a Música", p(dirs::audio_dir())),
        "videos" => ("os Vídeos", p(dirs::video_dir())),
        "projetos" | "projectos" => ("os Projetos", Some(crate::profile::projects_dir().to_string_lossy().into_owned())),
        "pasta pessoal" | "home" | "utilizador" => ("a pasta pessoal", p(dirs::home_dir())),
        "este computador" | "o meu computador" | "meu computador" | "o meu pc" | "meu pc" | "pc" => ("Este Computador", Some("shell:MyComputerFolder".into())),
        "reciclagem" | "lixo" | "reciclagem do windows" => ("a Reciclagem", Some("shell:RecycleBinFolder".into())),
        "disco c" | "c" => ("o disco C", Some("C:\\".into())),
        _ => return None,
    };
    path.map(|path| (name.to_owned(), path))
}

/// A folder (or file) by the name said, under the places a person keeps things: the projects folder, Documentos,
/// Ambiente de trabalho, Transferências and the home folder, up to 3 levels deep. The shallowest match wins.
/// `either`: when the person did not say pasta or ficheiro, both kinds can match (folders first).
fn find_on_disk(spoken: &str, files: bool, either: bool) -> Option<(String, String)> {
    let words: Vec<String> = spoken.split_whitespace().map(str::to_owned).collect();
    if words.is_empty() {
        return None;
    }
    let roots = [Some(crate::profile::projects_dir()), dirs::document_dir(), dirs::desktop_dir(), dirs::download_dir(), dirs::home_dir()];
    let matches = |name: &str| {
        let n = crate::voice::norm(name.rsplit_once('.').filter(|(_, ext)| ext.len() <= 5).map_or(name, |(stem, _)| stem));
        let cand: Vec<&str> = n.split_whitespace().collect();
        n == spoken || words.iter().all(|w| cand.iter().any(|c| c == w || (w.len() >= 4 && c.starts_with(w.as_str()))))
    };
    let mut best: Option<(usize, usize, String, String)> = None; // (kind rank, depth, label, path)
    for root in roots.into_iter().flatten() {
        let mut stack = vec![(root, 0usize)];
        let mut visited = 0;
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                visited += 1;
                if visited > 20_000 {
                    break;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "AppData" | "$RECYCLE.BIN") {
                    continue;
                }
                let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let kind_ok = if is_dir { !files || either } else { files || either };
                if kind_ok && matches(&name) {
                    let rank = usize::from(!is_dir);
                    if best.as_ref().is_none_or(|b| (rank, depth) < (b.0, b.1)) {
                        best = Some((rank, depth, format!("{} {name}", if is_dir { "a pasta" } else { "o ficheiro" }), e.path().to_string_lossy().into_owned()));
                    }
                }
                if is_dir && depth < 2 {
                    stack.push((e.path(), depth + 1));
                }
            }
        }
    }
    best.map(|(_, _, label, path)| (label, path))
}

/// The installed apps (desktop and Store) as the Start menu lists them: (name, app id).
fn start_apps() -> Vec<(String, String)> {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { $_.Name + '|' + $_.AppID }"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output();
    let Ok(out) = out else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.rsplit_once('|')).map(|(n, id)| (n.trim().to_owned(), id.trim().to_owned())).filter(|(n, id)| !n.is_empty() && !id.is_empty()).collect()
}

fn find_app(spoken: &str) -> Option<(String, String)> {
    pick(spoken, &start_apps())
}

/// The app the person meant: the exact name, or the shortest one that has all the words said.
fn pick(spoken: &str, apps: &[(String, String)]) -> Option<(String, String)> {
    let words: Vec<&str> = spoken.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    let normed: Vec<(String, &(String, String))> = apps.iter().map(|a| (crate::voice::norm(&a.0), a)).collect();
    if let Some((_, a)) = normed.iter().find(|(n, _)| n == spoken) {
        return Some((*a).clone());
    }
    normed
        .iter()
        .filter(|(n, _)| {
            let cand: Vec<&str> = n.split_whitespace().collect();
            words.iter().all(|w| cand.iter().any(|c| c == w || (w.len() >= 4 && c.starts_with(w))))
        })
        .min_by_key(|(n, _)| n.len())
        .map(|(_, a)| (*a).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> String {
        crate::voice::norm(s)
    }

    #[test]
    fn encodes_queries() {
        assert_eq!(urlenc("receitas de bacalhau"), "receitas+de+bacalhau");
        assert_eq!(urlenc("café & pão"), "caf%C3%A9+%26+p%C3%A3o");
    }

    #[test]
    fn searches() {
        let (q, e) = search_of("Pesquisa receitas de bacalhau.").unwrap();
        assert_eq!((q.as_str(), e.in_), ("receitas de bacalhau", "no Google"));
        let (q, e) = search_of("Jarvis, procura o tempo em Faro no YouTube").unwrap();
        assert_eq!((q.as_str(), e.in_), ("o tempo em Faro", "no YouTube"));
        let (q, e) = search_of("Pesquisa no YouTube música relaxante").unwrap();
        assert_eq!((q.as_str(), e.in_), ("música relaxante", "no YouTube"));
        let (q, _) = search_of("pesquisa por preço do ouro").unwrap();
        assert_eq!(q, "preço do ouro");
        assert!(search_of("o que tenho para fazer").is_none());
        assert!(search_of("pesquisa").is_none());
    }

    #[test]
    fn opens_sites_and_ignores_board_items() {
        let l = local("Abre o YouTube.", &n("Abre o YouTube.")).unwrap();
        assert_eq!(l.url.as_deref(), Some("https://www.youtube.com"));
        let l = local("Abre o exemplo ponto com", &n("Abre o exemplo ponto com")).unwrap();
        assert_eq!(l.url.as_deref(), Some("https://exemplo.com"));
        assert!(open_command(&n("abre o 8125")).is_none());
        assert!(open_command(&n("o que tenho para fazer")).is_none());
    }

    #[test]
    fn picks_the_app() {
        let apps: Vec<(String, String)> = ["Google Chrome", "Chrome Remote Desktop", "Microsoft Edge", "Visual Studio Code", "Spotify", "Microsoft Excel"].iter().map(|s| (s.to_string(), format!("id-{s}"))).collect();
        assert_eq!(pick("chrome", &apps).unwrap().0, "Google Chrome");
        assert_eq!(pick("excel", &apps).unwrap().0, "Microsoft Excel");
        assert_eq!(pick("visual studio code", &apps).unwrap().0, "Visual Studio Code");
        assert_eq!(pick("spotify", &apps).unwrap().0, "Spotify");
        assert!(pick("carlos", &apps).is_none());
    }

    #[test]
    fn time_and_weather_questions() {
        assert!(clock("que horas sao").unwrap().starts_with(['S', 'É']));
        assert!(clock("o que tenho para fazer").is_none());
        // "tempo" alone is not weather ("não tenho tempo").
        assert!(weather_question("nao tenho tempo para isto").is_none());
    }

    #[test]
    fn folders_by_name() {
        assert!(known_folder("downloads").is_some());
        assert!(known_folder("pasta documentos").is_some());
        assert_eq!(known_folder("este computador").unwrap().1, "shell:MyComputerFolder");
        assert!(known_folder("carlos").is_none());
    }

    #[test]
    fn finds_this_project_on_disk() {
        // The repository lives under the projects folder or the home folder (3 levels at most).
        if let Some((label, path)) = find_on_disk("jarvis", false, false) {
            assert!(label.starts_with("a pasta"));
            assert!(std::path::Path::new(&path).is_dir());
        }
    }

    #[test]
    fn browser_tasks() {
        let task = |s: &str| browser_task(s, &n(s));
        assert_eq!(task("Pede ao Claude no browser para procurar engenheiros no LinkedIn").as_deref(), Some("procurar engenheiros no LinkedIn"));
        assert!(task("No LinkedIn procura recrutadores de Lisboa e faz uma lista no Excel").is_some());
        assert!(task("Usa o Chrome para ver o preço do ouro").is_some());
        // Plain commands stay local.
        assert!(task("Pesquisa receitas no Google").is_none());
        assert!(task("Abre o LinkedIn").is_none());
        assert!(task("Pede ao Claude").is_none());
    }

    /// Needs the network: `cargo test -- --ignored live`.
    #[test]
    #[ignore]
    fn live_weather_and_apps() {
        let today = weather("Lisboa", false).unwrap();
        println!("{today}");
        assert!(today.starts_with("Em Lisboa estão"));
        assert!(weather("Porto", true).unwrap().starts_with("Amanhã em Porto"));
        assert!(weather("zzzxqqq", false).is_err());
        let apps = start_apps();
        println!("{} apps no menu Iniciar", apps.len());
        assert!(!apps.is_empty());
        println!("{:?}", pick("edge", &apps));
    }

    #[test]
    fn weather_codes() {
        assert_eq!(wmo(0), "céu limpo");
        assert_eq!(wmo(63), "chuva");
        assert_eq!(wmo(96), "trovoada");
    }
}

/* ---------- forecast for the home ---------- */

/// Today's weather for the card on the home.
#[derive(Clone)]
pub struct Forecast {
    pub place: String,
    pub now: Option<i64>,
    pub max: Option<i64>,
    pub min: Option<i64>,
    pub rain: Option<i64>,
    pub desc: &'static str,
}

fn forecast(city: &str) -> Result<Forecast, String> {
    let g = get_json("https://geocoding-api.open-meteo.com/v1/search", &[("name", city), ("count", "1"), ("language", "pt"), ("format", "json")])?;
    let place = g["results"].get(0).ok_or_else(|| format!("não conheço o sítio \"{city}\""))?;
    let (lat, lon) = (place["latitude"].as_f64().unwrap_or(0.0).to_string(), place["longitude"].as_f64().unwrap_or(0.0).to_string());
    let name = place["name"].as_str().unwrap_or(city).to_owned();
    let w = get_json(
        "https://api.open-meteo.com/v1/forecast",
        &[
            ("latitude", &lat),
            ("longitude", &lon),
            ("current", "temperature_2m,weather_code"),
            ("daily", "temperature_2m_max,temperature_2m_min,precipitation_probability_max"),
            ("timezone", "auto"),
            ("forecast_days", "1"),
        ],
    )?;
    let d = &w["daily"];
    let r = |v: &Value| v.as_f64().map(|x| x.round() as i64);
    Ok(Forecast {
        place: name,
        now: r(&w["current"]["temperature_2m"]),
        max: r(&d["temperature_2m_max"][0]),
        min: r(&d["temperature_2m_min"][0]),
        rain: r(&d["precipitation_probability_max"][0]),
        desc: wmo(w["current"]["weather_code"].as_i64().unwrap_or(-1)),
    })
}

/// The last forecast read, and a background refresh when it is old (every 30 min; every 2 min while there is none).
/// Never blocks the UI.
pub fn cached_forecast() -> Option<Forecast> {
    use std::{sync::Mutex, time::Instant};
    static CACHE: Mutex<Option<Forecast>> = Mutex::new(None);
    static AT: Mutex<Option<Instant>> = Mutex::new(None);
    let have = CACHE.lock().ok().is_some_and(|c| c.is_some());
    if let Ok(mut at) = AT.lock() {
        let every = if have { 1800 } else { 120 };
        if at.is_none_or(|t| t.elapsed().as_secs() > every) {
            *at = Some(Instant::now());
            std::thread::spawn(|| {
                let c = crate::settings::load().city;
                let city = if c.trim().is_empty() { "Lisboa".to_owned() } else { c.trim().to_owned() };
                if let Ok(f) = forecast(&city) {
                    if let Ok(mut cache) = CACHE.lock() {
                        *cache = Some(f);
                    }
                }
            });
        }
    }
    CACHE.lock().ok().and_then(|c| c.clone())
}
