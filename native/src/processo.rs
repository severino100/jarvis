//! "O meu processo": how this person works, written by them (never in a pack, never shared). Lives in
//! %APPDATA%\Jarvis\eu: processo.json (the stages of the pipeline, the Excel and its columns, when to follow up, what
//! the criteria are, whether Jarvis may fill the Excel) and modelos\ (the email and InMail templates, one .md each).
//!
//! Nothing here is fixed: the person edits it in the menu O meu processo or by asking in a
//! conversation (the AI answers with `[[PROCESSO: chave | valor]]`, shown as "Guardei … Desfazer"). It goes into every
//! conversation after Jarvis's rules, through `eu::prompt_block`. Sending an email or writing outside what is
//! allowed here still needs a clear "sim" in the conversation: this file never switches that off.

use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Processo {
    /// The stages of a candidate's pipeline, in order.
    pub stages: Vec<String>,
    /// The stage a candidate is rejected in (from any other).
    pub reject_stage: String,
    /// Another path through the stages, in the person's words ("Agendamento, Entrevista, Rejeitado").
    pub short_path: String,
    /// The Excel the person keeps their candidates in.
    pub excel: String,
    /// What each column of the Excel is: (what, the column's heading).
    pub columns: Vec<(String, String)>,
    /// Days without an answer until Jarvis reminds the person.
    pub followups: Vec<u32>,
    /// What eliminates a profile (hard and soft skills), in the person's words.
    pub criteria: String,
    /// Whether Jarvis may propose rows for the Excel (the person approves each one). Off until the person turns it on.
    pub excel_write: bool,
}

pub fn file() -> PathBuf {
    crate::eu::dir().join("processo.json")
}

pub fn templates_dir() -> PathBuf {
    crate::eu::dir().join("modelos")
}

pub fn load() -> Processo {
    fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Why processo.json cannot be read, when it exists but has an error (it is ignored until fixed or saved over).
pub fn problem() -> Option<String> {
    let t = fs::read_to_string(file()).ok()?;
    serde_json::from_str::<Processo>(&t).err().map(|e| e.to_string())
}

pub fn save(p: &Processo) {
    crate::eu::ensure();
    // A file with an error is kept aside before it is replaced, so nothing the person wrote by hand is lost.
    if problem().is_some() {
        let _ = fs::copy(file(), crate::eu::dir().join("processo.com-erro.json"));
    }
    if let Ok(t) = serde_json::to_string_pretty(p) {
        let _ = fs::write(file(), t);
    }
}

/// A starting point the person can take and change: the stages of the usual pipeline with a client.
pub const SUGGESTED_STAGES: &[&str] = &[
    "Agendamento",
    "Entrevista",
    "Proposta",
    "Aceite",
    "NDA enviado",
    "Teste enviado",
    "Teste enviado ao cliente",
    "Aprovado 1.ª entrevista cliente",
    "Aprovado 2.ª",
    "Contratado",
];

/* ---------- fields: the same text the screen edits and the AI writes ---------- */

/// (key, what it is). The keys are what `[[PROCESSO: chave | valor]]` uses.
pub const FIELDS: &[(&str, &str)] = &[
    ("fases", "as fases do processo, em ordem, separadas por >"),
    ("rejeicao", "o nome da fase de rejeitado"),
    ("caminho_curto", "outro caminho pelas fases, por palavras da pessoa"),
    ("excel", "o caminho do ficheiro Excel"),
    ("colunas", "o que é cada coluna do Excel: o que=Coluna; o que=Coluna"),
    ("seguimentos", "dias sem resposta até lembrar, separados por vírgulas"),
    ("criterios", "o que elimina um perfil (hard e soft skills)"),
    ("excel_escrita", "sim ou nao: o Jarvis pode propor linhas para o Excel"),
];

fn split_list(v: &str, seps: &[char]) -> Vec<String> {
    v.split(|c| seps.contains(&c)).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()
}

/// A field as text, the way `set` takes it back.
pub fn get(p: &Processo, key: &str) -> String {
    match key {
        "fases" => p.stages.join(" > "),
        "rejeicao" => p.reject_stage.clone(),
        "caminho_curto" => p.short_path.clone(),
        "excel" => p.excel.clone(),
        "colunas" => p.columns.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "),
        "seguimentos" => p.followups.iter().map(u32::to_string).collect::<Vec<_>>().join(", "),
        "criterios" => p.criteria.clone(),
        "excel_escrita" => (if p.excel_write { "sim" } else { "nao" }).to_owned(),
        _ => String::new(),
    }
}

/// Sets a field from text. False when the key is unknown or the value makes no sense (nothing changes then).
pub fn set(p: &mut Processo, key: &str, value: &str) -> bool {
    let value = value.trim();
    match key {
        "fases" => p.stages = split_list(value, &['>', '\n']),
        "rejeicao" => p.reject_stage = value.to_owned(),
        "caminho_curto" => p.short_path = value.to_owned(),
        "excel" => p.excel = value.trim_matches('"').to_owned(),
        "colunas" => {
            p.columns = split_list(value, &[';', '\n'])
                .into_iter()
                .filter_map(|c| c.split_once('=').map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect()
        }
        "seguimentos" => p.followups = split_list(value, &[',', ';', ' ']).iter().filter_map(|d| d.parse::<u32>().ok()).filter(|d| (1..=90).contains(d)).collect(),
        "criterios" => p.criteria = value.to_owned(),
        "excel_escrita" => match value.to_lowercase().as_str() {
            "sim" | "s" | "true" | "ligado" => p.excel_write = true,
            "nao" | "não" | "n" | "false" | "desligado" => p.excel_write = false,
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// "checklist:onboarding" and "modelo:contacto" are not fields: they save a whole text under a name.
fn note_key(key: &str) -> Option<(Kind, String)> {
    let (kind, name) = key.split_once(':')?;
    let kind = match kind.trim() {
        "checklist" => Kind::Checklist,
        "modelo" => Kind::Template,
        _ => return None,
    };
    Some((kind, name.trim().to_owned()))
}

/// "lembrete:2026-01-09" is a reminder for that day, not a field: the date, when it is a real one.
fn reminder_key(key: &str) -> Option<chrono::NaiveDate> {
    let date = key.strip_prefix("lembrete:")?.trim();
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

/* ---------- reminders: a day and a text, Jarvis tells the person when the day comes ---------- */

#[derive(Clone, Serialize, Deserialize)]
pub struct Reminder {
    /// YYYY-MM-DD
    pub date: String,
    pub text: String,
    /// Already told to the person.
    #[serde(default)]
    pub told: bool,
}

fn reminders_file() -> PathBuf {
    crate::eu::dir().join("lembretes.json")
}

/// All reminders, soonest first.
pub fn reminders() -> Vec<Reminder> {
    let mut v: Vec<Reminder> = fs::read_to_string(reminders_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v.sort_by(|a, b| a.date.cmp(&b.date));
    v
}

fn save_reminders(v: &[Reminder]) {
    let _ = fs::create_dir_all(crate::eu::dir());
    let _ = fs::write(reminders_file(), serde_json::to_string_pretty(v).unwrap_or_default());
}

pub fn add_reminder(date: chrono::NaiveDate, text: &str) {
    let (date, mut v) = (date.format("%Y-%m-%d").to_string(), reminders());
    if !v.iter().any(|r| r.date == date && r.text == text) {
        v.push(Reminder { date, text: text.to_owned(), told: false });
        save_reminders(&v);
    }
}

pub fn remove_reminder(date: chrono::NaiveDate, text: &str) {
    let date = date.format("%Y-%m-%d").to_string();
    let mut v = reminders();
    v.retain(|r| !(r.date == date && r.text == text));
    save_reminders(&v);
}

/// Deletes by position in `reminders()` (the screen's Apagar).
pub fn delete_reminder(index: usize) {
    let mut v = reminders();
    if index < v.len() {
        v.remove(index);
        save_reminders(&v);
    }
}

/// The reminders whose day has come and were not told yet; they are marked as told. (date, text)
pub fn take_due(today: chrono::NaiveDate) -> Vec<(String, String)> {
    let today = today.format("%Y-%m-%d").to_string();
    let mut v = reminders();
    let due: Vec<(String, String)> = v.iter().filter(|r| !r.told && r.date <= today).map(|r| (r.date.clone(), r.text.clone())).collect();
    if !due.is_empty() {
        v.iter_mut().filter(|r| r.date <= today).for_each(|r| r.told = true);
        save_reminders(&v);
    }
    due
}

/// Called every few seconds by the app: a notification for each reminder whose day has come.
pub fn remind_due() {
    let today = chrono::Local::now().date_naive();
    for (date, text) in take_due(today) {
        let late = date != today.format("%Y-%m-%d").to_string();
        let title = if late { format!("Lembrete (era para {date})") } else { "Lembrete de hoje".to_owned() };
        crate::notify::notify(&title, &text, crate::app::AppEvent::Go(crate::app::View::Process));
    }
}

fn note_body(kind: Kind, value: &str) -> String {
    let body = value.replace("\\n", "\n");
    if kind == Kind::Checklist { body.replace(" ; ", "\n") } else { body }
}

/// What a change did, for the "Guardei … Desfazer" note: the field's name, the new text and the text before.
pub struct Change {
    pub key: String,
    pub text: String,
    pub previous: String,
}

/// Applies one `[[PROCESSO: chave | valor]]` and saves. None when the key or the value is not valid.
pub fn apply(key: &str, value: &str) -> Option<Change> {
    let key = key.trim().to_lowercase();
    if let Some(date) = reminder_key(&key) {
        let text = value.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        add_reminder(date, &text);
        // "previous" is the text itself: undoing a reminder removes that one.
        return Some(Change { text: format!("lembrete a {date}: {text}"), key, previous: text });
    }
    if let Some((kind, name)) = note_key(&key) {
        // A line is one mark, so the text comes with a literal \n (and, in a checklist, " ; ") where a new line goes.
        let body = note_body(kind, value);
        let previous = notes(kind).into_iter().find(|(n, _)| *n == crate::eu::slug(&name)).map(|(_, b)| b).unwrap_or_default();
        if !save_note(kind, &name, &body) {
            return None;
        }
        let text = format!("{key}: {}", body.trim().replace('\n', " · "));
        return Some(Change { key, text, previous });
    }
    let mut p = load();
    let previous = get(&p, &key);
    if !set(&mut p, &key, value) {
        return None;
    }
    save(&p);
    let text = get(&p, &key);
    Some(Change { text: format!("{key}: {}", if text.is_empty() { "(vazio)".into() } else { text }), key, previous })
}

/// "Desfazer": the field goes back to what it was.
pub fn restore(key: &str, previous: &str) {
    if let Some(date) = reminder_key(key) {
        remove_reminder(date, previous);
        return;
    }
    if let Some((kind, name)) = note_key(key) {
        if previous.trim().is_empty() {
            remove_note(kind, &crate::eu::slug(&name));
        } else {
            save_note(kind, &name, previous);
        }
        return;
    }
    let mut p = load();
    if set(&mut p, key, previous) {
        save(&p);
    }
}

/* ---------- templates and checklists: texts the person pastes, one .md each ---------- */

/// What kind of text: an email or message template (modelos\), or a checklist for an administrative task
/// (checklists\: onboarding, offboarding, medicina do trabalho…).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Template,
    Checklist,
}

impl Kind {
    pub fn dir(self) -> PathBuf {
        match self {
            Kind::Template => templates_dir(),
            Kind::Checklist => checklists_dir(),
        }
    }
}

pub fn checklists_dir() -> PathBuf {
    crate::eu::dir().join("checklists")
}

pub fn templates() -> Vec<(String, String)> {
    notes(Kind::Template)
}

pub fn checklists() -> Vec<(String, String)> {
    notes(Kind::Checklist)
}

/// The texts of a kind: the name (the file name without .md) and its text.
pub fn notes(kind: Kind) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = fs::read_dir(kind.dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), fs::read_to_string(&p).unwrap_or_default()))
        .collect();
    out.sort();
    out
}

/// Saves a text the person wrote or pasted; the same name replaces the old text. False when the name or text is empty.
pub fn save_note(kind: Kind, name: &str, body: &str) -> bool {
    let s = crate::eu::slug(name);
    if s.is_empty() || body.trim().is_empty() {
        return false;
    }
    let _ = fs::create_dir_all(kind.dir());
    fs::write(kind.dir().join(format!("{s}.md")), format!("{}\n", body.trim())).is_ok()
}

pub fn remove_note(kind: Kind, name: &str) {
    if !name.is_empty() && !name.contains(['/', '\\', '.']) {
        let _ = fs::remove_file(kind.dir().join(format!("{name}.md")));
    }
}

/* ---------- the person's Excel, read-only ---------- */

/// How much of the Excel goes into a conversation: the first sheet, the first rows, cut at this many characters.
const EXCEL_MAX_ROWS: usize = 300;
const EXCEL_MAX_CHARS: usize = 12_000;

fn cell(d: &calamine::Data) -> String {
    use calamine::Data;
    match d {
        Data::Empty => String::new(),
        Data::DateTime(dt) => {
            // Excel counts days from 1899-12-30 (the time is the fraction of the day).
            let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30).unwrap();
            let v = dt.as_f64();
            match base.checked_add_signed(chrono::Duration::days(v.floor() as i64)) {
                Some(date) if v.fract() > 0.0 => {
                    let secs = (v.fract() * 86_400.0).round() as u32;
                    format!("{} {:02}:{:02}", date.format("%Y-%m-%d"), secs / 3600, secs % 3600 / 60)
                }
                Some(date) => date.format("%Y-%m-%d").to_string(),
                None => v.to_string(),
            }
        }
        d => d.to_string().replace(['\n', '\r', '|'], " ").trim().to_owned(),
    }
}

/// The first sheet of the Excel as text, one row per line, cells separated by " | ". Read each time the file changes
/// (a Teams file is only read, never written, and an Excel that is open still reads).
pub(crate) fn read_excel(path: &str) -> Result<String, String> {
    use calamine::{open_workbook_auto, Reader};
    // A .csv is already text: the first lines, as they are.
    if path.to_lowercase().ends_with(".csv") {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut out = String::new();
        let mut shown = 0;
        for l in &lines {
            if shown >= EXCEL_MAX_ROWS || out.len() + l.len() > EXCEL_MAX_CHARS {
                break;
            }
            out.push_str(l);
            out.push('\n');
            shown += 1;
        }
        if shown == 0 {
            return Err("o ficheiro está vazio".into());
        }
        if shown < lines.len() {
            out.push_str(&format!("(o resto não está aqui: mostrei as primeiras {shown} linhas)\n"));
        }
        return Ok(out);
    }
    let mut wb = open_workbook_auto(path).map_err(|e| e.to_string())?;
    let name = wb.sheet_names().first().cloned().ok_or("o ficheiro não tem folhas")?;
    let range = wb.worksheet_range(&name).map_err(|e| e.to_string())?;
    let mut out = format!("Folha \"{name}\":\n");
    let (mut rows, mut cut) = (0usize, false);
    for row in range.rows() {
        let cells: Vec<String> = row.iter().map(cell).collect();
        if cells.iter().all(|c| c.is_empty()) {
            continue;
        }
        let line = cells.join(" | ").trim_end_matches([' ', '|']).to_owned();
        if rows >= EXCEL_MAX_ROWS || out.len() + line.len() > EXCEL_MAX_CHARS {
            cut = true;
            break;
        }
        out.push_str(&line);
        out.push('\n');
        rows += 1;
    }
    if rows == 0 {
        return Err("a primeira folha está vazia".into());
    }
    if cut {
        out.push_str(&format!("(o resto não está aqui: mostrei as primeiras {rows} linhas; pede a {} para colar as que faltam)\n", crate::profile::name()));
    }
    Ok(out)
}

/// The Excel for the prompt, read again only when the file changed.
fn excel_text(path: &str) -> String {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(String, std::time::SystemTime, String)>> = Mutex::new(None);
    let stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
    let mut c = CACHE.lock().unwrap();
    if let (Some((p, t, text)), Some(s)) = (c.as_ref(), stamp) {
        if p == path && *t == s {
            return text.clone();
        }
    }
    match (read_excel(path), stamp) {
        (Ok(text), Some(s)) => {
            *c = Some((path.to_owned(), s, text.clone()));
            text
        }
        (Ok(text), None) => text,
        (Err(e), _) => format!("(não consegui ler o ficheiro: {e})"),
    }
}

/* ---------- the prompt ---------- */

/// What goes into every conversation: this person's process. Empty when nothing was set.
pub fn prompt_block() -> String {
    let p = load();
    let tpl = templates();
    let lists = checklists();
    let pending: Vec<Reminder> = reminders().into_iter().filter(|r| !r.told).collect();
    if p == Processo::default() && tpl.is_empty() && lists.is_empty() && pending.is_empty() {
        return String::new();
    }
    let name = crate::profile::name();
    let mut out = format!("O processo de trabalho de {name} (escrito por {name}, muda quando {name} mudar; usa-o em vez de pressupor um processo):");
    if !p.stages.is_empty() {
        out.push_str(&format!("\n\nFases de um candidato, por ordem: {}.", p.stages.join(" > ")));
        if !p.reject_stage.is_empty() {
            out.push_str(&format!(" Em qualquer fase pode passar a \"{}\".", p.reject_stage));
        }
        if !p.short_path.is_empty() {
            out.push_str(&format!(" Outro caminho: {}.", p.short_path));
        }
    }
    if !pending.is_empty() {
        let list: Vec<String> = pending.iter().map(|r| format!("- {}: {}", r.date, r.text)).collect();
        out.push_str(&format!("\n\nLembretes que {name} ainda vai receber (já marcados, não os repitas):\n{}", list.join("\n")));
    }
    if !p.followups.is_empty() {
        let days: Vec<String> = p.followups.iter().map(u32::to_string).collect();
        out.push_str(&format!("\n\nSeguimentos: lembra {name} de quem não respondeu ao fim de {} dias.", days.join(" e ")));
    }
    if !p.criteria.is_empty() {
        out.push_str(&format!("\n\nCritérios eliminatórios (hard e soft skills), pelas palavras de {name}. Avalia o perfil só por estes e pelo que a vaga pede, e explica a decisão:\n{}", p.criteria));
    }
    if !p.excel.is_empty() || !p.columns.is_empty() {
        out.push_str(&format!("\n\nO registo de candidatos de {name} é um Excel"));
        if !p.excel.is_empty() {
            out.push_str(&format!(" em {}", p.excel));
        }
        out.push('.');
        if !p.columns.is_empty() {
            let cols: Vec<String> = p.columns.iter().map(|(k, v)| format!("{k} = coluna \"{v}\"")).collect();
            out.push_str(&format!(" Colunas: {}.", cols.join("; ")));
        }
        let rule = if p.excel_write {
            " Podes propor a linha a acrescentar ou a atualizar quando {nome} contactar um candidato ou mudar de fase: mostra-a em texto e, no fim da resposta, põe uma linha sozinha `[[EXCEL: nova | o que=valor; o que=valor]]` (linha nova) ou `[[EXCEL: Nome do candidato | o que=valor]]` (muda só essas células da linha dele), com os \"o que\" das colunas acima e datas como AAAA-MM-DD. O Jarvis mostra um cartão com Aplicar e Ignorar; só escreve quando {nome} carregar em Aplicar. Nunca dizes que já está no Excel."
        } else {
            " Por agora não propões linhas para o Excel nem o alteras; só o lês."
        };
        out.push_str(&rule.replace("{nome}", &name));
        // The content, read now and only for reading: the person never has to paste it.
        if !p.excel.is_empty() {
            out.push_str(&format!(
                "\n\nO que está no Excel de {name} agora (lido do ficheiro deste PC, só para leitura; as colunas são as da primeira linha). Usa-o para seguimentos, para ver se um candidato já foi contactado e para propor a linha seguinte:\n{}",
                excel_text(&p.excel)
            ));
        }
    }
    if !tpl.is_empty() {
        let list: String = tpl.iter().map(|(n, b)| format!("\n\n--- {n} ---\n{}", b.chars().take(2000).collect::<String>().trim())).collect();
        out.push_str(&format!("\n\nModelos de {name} (emails e mensagens). Quando {name} pedir uma destas mensagens, parte do modelo e muda só o que for preciso (nomes, vaga, datas); não inventes dados que faltem:{list}"));
    }
    if !lists.is_empty() {
        let list: String = lists.iter().map(|(n, b)| format!("\n\n--- {n} ---\n{}", b.chars().take(2500).collect::<String>().trim())).collect();
        out.push_str(&format!("\n\nChecklists de {name} (tarefas administrativas, como onboarding, offboarding, medicina do trabalho ou seguro). Quando {name} pedir uma destas tarefas, segue a checklist dela, com as datas a partir da que {name} indicar, e prepara os emails que fizerem falta em rascunho; não acrescentes passos que {name} não tem, só sugere-os à parte:{list}"));
    }
    out
}

/// The first message of "Fazer a entrevista": the AI interviews the person one question at a time and saves each
/// answer with `[[PROCESSO: …]]`. What was already set is shown, so a second run only adjusts.
pub fn interview_prompt() -> String {
    let keys: String = FIELDS.iter().map(|(k, d)| format!("\n- {k}: {d}")).collect();
    format!(
        "Vamos configurar o meu processo de trabalho. Faz-me uma entrevista curta, UMA pergunta de cada vez, e espera a minha resposta antes da seguinte. Em cada resposta, guarda o que eu disse com uma linha sozinha `[[PROCESSO: chave | valor]]` no fim da tua mensagem (uma por campo, sem inventar nada que eu não tenha dito). As chaves:{keys}

Perguntas, por esta ordem, saltando as que eu já tiver configurado (diz-me o que já tenho e pergunta só se quero mudar):
1. Que fases tem o meu processo, do primeiro contacto à contratação? Há um caminho mais curto (por exemplo, rejeitado depois da primeira entrevista)?
2. Qual é o ficheiro Excel onde guardo os candidatos, e que colunas tem?
3. Que critérios eliminam um perfil (hard e soft skills)?
4. Ao fim de quantos dias sem resposta queres que te lembre?
5. Queres que te proponha a linha do Excel depois de contactares um candidato? (Tu aprovas sempre; eu nunca escrevo no ficheiro sem o teu sim.)
6. Tens modelos de email para colar? Diz-me que vais colá-los no menu O meu processo.
7. Que tarefas administrativas fazes (onboarding, offboarding, medicina do trabalho, seguro, timesheets, encomendas, faturas…)? Para cada uma que queiras, os passos que segues: diz-mos (ou cola a que já tens) e eu guardo-a como checklist dessa tarefa, com `[[PROCESSO: checklist:nome | passo ; passo ; passo]]`.

No fim, resume numa lista curta o que ficou guardado e lembra-me que posso mudar tudo no menu O meu processo.

O que já está configurado:\n{}",
        current_summary()
    )
}

fn current_summary() -> String {
    let p = load();
    let lines: Vec<String> = FIELDS.iter().filter_map(|(k, _)| Some((k, get(&p, k))).filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("- {k}: {v}"))).collect();
    if lines.is_empty() { "(nada ainda)".to_owned() } else { lines.join("\n") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_can_save_and_undo_a_checklist() {
        // Nothing here touches the disk: the saving itself is save_note, which the screen already uses.
        let (kind, name) = note_key("checklist:Medicina do trabalho").unwrap();
        assert!(kind == Kind::Checklist && name == "Medicina do trabalho");
        assert!(note_key("modelo:contacto").is_some_and(|(k, _)| k == Kind::Template));
        assert!(note_key("fases").is_none() && note_key("outra:coisa").is_none());
        assert_eq!(note_body(Kind::Checklist, "Pedir portátil ; Enviar contrato"), "Pedir portátil\nEnviar contrato");
        assert_eq!(note_body(Kind::Template, "Olá,\\nTudo bem?"), "Olá,\nTudo bem?");
        let reply = "Guardei.\n[[PROCESSO: checklist:onboarding | A ; B]]";
        assert_eq!(crate::brain::read_process(reply), [("checklist:onboarding".to_owned(), "A ; B".to_owned())]);
    }

    #[test]
    fn a_reminder_key_needs_a_real_date() {
        assert!(reminder_key("lembrete:2026-01-09").is_some());
        assert!(reminder_key("lembrete: 2026-01-09 ").is_some());
        assert!(reminder_key("lembrete:2026-13-40").is_none());
        assert!(reminder_key("lembrete:amanhã").is_none());
        assert!(reminder_key("fases").is_none());
    }

    #[test]
    fn fields_round_trip() {
        let mut p = Processo::default();
        assert!(set(&mut p, "fases", "Agendamento > Entrevista > Proposta"));
        assert_eq!(p.stages, ["Agendamento", "Entrevista", "Proposta"]);
        assert_eq!(get(&p, "fases"), "Agendamento > Entrevista > Proposta");
        assert!(set(&mut p, "colunas", "nome=Nome; linkedin = LinkedIn; lixo"));
        assert_eq!(p.columns, [("nome".to_owned(), "Nome".to_owned()), ("linkedin".to_owned(), "LinkedIn".to_owned())]);
        assert!(set(&mut p, "seguimentos", "3, 7, 0, abc, 200"));
        assert_eq!(p.followups, [3, 7]);
        assert!(!p.excel_write);
        assert!(set(&mut p, "excel_escrita", "Sim"));
        assert!(p.excel_write);
        assert!(set(&mut p, "excel_escrita", "não"));
        assert!(!p.excel_write);
        // What makes no sense changes nothing.
        assert!(!set(&mut p, "excel_escrita", "talvez"));
        assert!(!set(&mut p, "inexistente", "x"));
        assert!(!p.excel_write);
        // "Desfazer" puts the text of before back.
        let before = get(&p, "fases");
        assert!(set(&mut p, "fases", "A > B"));
        assert!(set(&mut p, "fases", &before));
        assert_eq!(p.stages.len(), 3);
    }

    #[test]
    fn the_excel_is_read_as_text() {
        let d = std::env::temp_dir().join(format!("jarvis-processo-csv-{}", std::process::id()));
        let _ = fs::create_dir_all(&d);
        let f = d.join("candidatos.csv");
        fs::write(&f, "Nome;Situação\nAna;Entrevista\n\nRui;Sem resposta\n").unwrap();
        let t = read_excel(&f.to_string_lossy()).unwrap();
        assert_eq!(t, "Nome;Situação\nAna;Entrevista\nRui;Sem resposta\n");
        // A missing or empty file is said, not hidden.
        assert!(read_excel(&d.join("nao-existe.xlsx").to_string_lossy()).is_err());
        fs::write(&f, "\n\n").unwrap();
        assert!(read_excel(&f.to_string_lossy()).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_ai_writes_a_field_with_a_mark() {
        let reply = "Guardei as fases.\n[[PROCESSO: fases | Contacto > Entrevista > Proposta]]\nE o Excel?";
        let m = crate::brain::read_process(reply);
        assert_eq!(m, [("fases".to_owned(), "Contacto > Entrevista > Proposta".to_owned())]);
        assert_eq!(crate::brain::strip_marks(reply), "Guardei as fases.\n\nE o Excel?");
        assert_eq!(crate::brain::hide_partial("Ok.\n[[PROCESSO: fa"), "Ok.\n");
    }
}
