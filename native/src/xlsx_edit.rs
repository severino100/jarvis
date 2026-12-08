//! Writing to the person's Excel (rh mode), the careful way. Jarvis only writes after the person pressed "Aplicar" on a
//! card in the chat, and it:
//! - changes only the cells it was asked to (the rest of the .xlsx is copied byte for byte: formats, other sheets,
//!   formulas, filters),
//! - keeps a copy of the file first (eu\copias),
//! - refuses when the file is open in Excel (it is locked) or when a cell it must change holds a formula,
//! - never touches anything but the first sheet.
//! Text goes in as inline strings (Excel turns them into shared strings on the next save). A new line goes right
//! after the last one; an Excel Table does not grow by itself (the person extends it in Excel).

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// One change to the Excel: a new line (`who` = "nova") or cells of an existing line (`who` = the name in the
/// name column). `cells` is (what, value) in the person's words (the keys of "O meu processo" → colunas).
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Edit {
    pub who: String,
    pub cells: Vec<(String, String)>,
}

/// `[[EXCEL: quem | o que=valor; o que=valor]]` → the edit. None when nothing usable is in it.
pub fn parse(who: &str, spec: &str) -> Option<Edit> {
    let cells: Vec<(String, String)> = spec
        .split(';')
        .filter_map(|c| c.split_once('='))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect();
    let who = who.trim();
    if who.is_empty() || cells.is_empty() {
        return None;
    }
    Some(Edit { who: who.to_owned(), cells })
}

/// What the card says.
pub fn describe(e: &Edit) -> String {
    let cells = e.cells.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(" · ");
    if e.who.eq_ignore_ascii_case("nova") {
        format!("Linha nova — {cells}")
    } else {
        format!("{} — {cells}", e.who)
    }
}

fn col_letters(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s
}

fn col_index(letters: &str) -> usize {
    letters.bytes().fold(0, |a, b| a * 26 + (b - b'A') as usize + 1) - 1
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Excel's serial number for a date written as 2026-11-20 or 20/11/2026.
fn date_serial(v: &str) -> Option<i64> {
    let d = chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").or_else(|_| chrono::NaiveDate::parse_from_str(v, "%d/%m/%Y")).ok()?;
    Some((d - chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?).num_days())
}

/// The cell as XML. `numeric` says the cells above it hold numbers or dates (so a date or number is stored as one).
fn cell_xml(col: usize, row: usize, style: Option<&str>, value: &str, numeric: bool) -> String {
    let r = format!("{}{}", col_letters(col), row);
    let s = style.map(|s| format!(" s=\"{s}\"")).unwrap_or_default();
    if numeric {
        if let Some(n) = date_serial(value) {
            return format!("<c r=\"{r}\"{s}><v>{n}</v></c>");
        }
        let plain = value.replace(',', ".");
        if plain.parse::<f64>().is_ok() && !value.starts_with('0') || value == "0" {
            return format!("<c r=\"{r}\"{s}><v>{plain}</v></c>");
        }
    }
    format!("<c r=\"{r}\"{s} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", esc(value))
}

struct Sheet {
    /// Names of the headers (lowercase) with their column (0-based).
    headers: Vec<(String, usize)>,
    header_row: usize,
    /// Rows (1-based) with the text of every non-empty cell: (row, [(col, text)]).
    rows: Vec<(usize, Vec<(usize, String)>)>,
    last_row: usize,
}

fn read_sheet(path: &Path) -> Result<Sheet, String> {
    use calamine::{open_workbook_auto, Reader};
    let mut wb = open_workbook_auto(path).map_err(|e| e.to_string())?;
    let name = wb.sheet_names().first().cloned().ok_or("o ficheiro não tem folhas")?;
    let range = wb.worksheet_range(&name).map_err(|e| e.to_string())?;
    let (r0, c0) = range.start().ok_or("a folha está vazia")?;
    let (r0, c0) = (r0 as usize, c0 as usize);
    let mut rows = Vec::new();
    for (i, row) in range.rows().enumerate() {
        let cells: Vec<(usize, String)> = row.iter().enumerate().map(|(j, d)| (c0 + j, d.to_string().trim().to_owned())).filter(|(_, t)| !t.is_empty()).collect();
        if !cells.is_empty() {
            rows.push((r0 + i + 1, cells));
        }
    }
    let (header_row, headers) = rows
        .iter()
        .find(|(_, c)| c.len() >= 2)
        .map(|(r, c)| (*r, c.iter().map(|(j, t)| (t.to_lowercase(), *j)).collect::<Vec<_>>()))
        .ok_or("não encontrei a linha dos títulos das colunas")?;
    let last_row = rows.last().map(|(r, _)| *r).unwrap_or(header_row);
    Ok(Sheet { headers, header_row, rows, last_row })
}

impl Sheet {
    /// The column for what the person calls it: through "colunas" (o que=Coluna), or the title itself.
    fn column(&self, key: &str, columns: &[(String, String)]) -> Result<usize, String> {
        let key = key.to_lowercase();
        let title = columns.iter().find(|(k, _)| k.to_lowercase() == key).map(|(_, v)| v.to_lowercase()).unwrap_or(key.clone());
        self.headers.iter().find(|(h, _)| *h == title).map(|(_, c)| *c).ok_or_else(|| format!("não há a coluna \"{title}\" no Excel (vê as colunas em O meu processo)"))
    }
}

/// Finds the first worksheet's path inside the .xlsx (xl/worksheets/sheet1.xml in most files).
fn first_sheet_path(zip: &mut zip::ZipArchive<fs::File>) -> Result<String, String> {
    let mut read = |name: &str| -> Result<String, String> {
        let mut s = String::new();
        zip.by_name(name).map_err(|_| format!("falta {name} no ficheiro"))?.read_to_string(&mut s).map_err(|e| e.to_string())?;
        Ok(s)
    };
    let wb = read("xl/workbook.xml")?;
    let rels = read("xl/_rels/workbook.xml.rels")?;
    let rid = Regex::new(r#"<sheet\b[^>]*\br:id="([^"]+)""#).unwrap().captures(&wb).map(|c| c[1].to_owned()).ok_or("não encontrei a primeira folha")?;
    let rel = Regex::new(r#"<Relationship\b[^>]*>"#).unwrap().find_iter(&rels).map(|m| m.as_str()).find(|r| r.contains(&format!("Id=\"{rid}\""))).ok_or("não encontrei a primeira folha")?;
    let target = Regex::new(r#"Target="([^"]+)""#).unwrap().captures(rel).map(|c| c[1].to_owned()).ok_or("não encontrei a primeira folha")?;
    Ok(if let Some(t) = target.strip_prefix('/') { t.to_owned() } else { format!("xl/{target}") })
}

/// Puts the cells into the sheet's XML: in the row `row` (it is created after the last when it does not exist).
/// `styles`: the style and "numeric" of each column's cell in the row above (the model for a new cell).
fn put_cells(xml: &str, row: usize, cells: &[(usize, String, bool)], models: &dyn Fn(usize) -> (Option<String>, bool)) -> Result<String, String> {
    let row_re = Regex::new(&format!(r#"(?s)<row r="{row}"(?P<attrs>[^>]*?)(?:/>|>(?P<body>.*?)</row>)"#)).unwrap();
    let cell_re = Regex::new(r#"(?s)<c r="(?P<col>[A-Z]+)(?P<row>\d+)"(?P<attrs>[^>]*?)(?:/>|>(?P<body>.*?)</c>)"#).unwrap();
    let existing = row_re.captures(xml);
    let mut have: Vec<(usize, String)> = Vec::new();
    if let Some(c) = &existing {
        for m in cell_re.captures_iter(c.name("body").map(|b| b.as_str()).unwrap_or_default()) {
            have.push((col_index(&m["col"]), m[0].to_owned()));
        }
    }
    for (col, value, _) in cells {
        let old = have.iter().position(|(c, _)| c == col);
        let (style, numeric) = match old.map(|i| &have[i].1) {
            Some(x) => {
                if x.contains("<f") {
                    return Err(format!("a coluna {} tem uma fórmula nessa linha, e eu não escrevo por cima de fórmulas", col_letters(*col)));
                }
                let style = Regex::new(r#"\bs="(\d+)""#).unwrap().captures(x.split('>').next().unwrap_or_default()).map(|c| c[1].to_owned());
                let numeric = !x.split('>').next().unwrap_or_default().contains(" t=") && x.contains("<v>");
                (style.or_else(|| models(*col).0), numeric || models(*col).1)
            }
            None => models(*col),
        };
        let new = cell_xml(*col, row, style.as_deref(), value, numeric);
        match old {
            Some(i) => have[i].1 = new,
            None => have.push((*col, new)),
        }
    }
    have.sort_by_key(|(c, _)| *c);
    let body: String = have.into_iter().map(|(_, x)| x).collect();
    Ok(match existing {
        Some(c) => {
            let attrs = c.name("attrs").map(|a| a.as_str().trim_end_matches('/')).unwrap_or_default();
            xml.replacen(&c[0], &format!("<row r=\"{row}\"{attrs}>{body}</row>"), 1)
        }
        None => {
            let new = format!("<row r=\"{row}\">{body}</row>");
            if xml.contains("</sheetData>") {
                xml.replacen("</sheetData>", &format!("{new}</sheetData>"), 1)
            } else if xml.contains("<sheetData/>") {
                xml.replacen("<sheetData/>", &format!("<sheetData>{new}</sheetData>"), 1)
            } else {
                return Err("não percebi a folha do Excel".into());
            }
        }
    })
}

/// The style/numeric model for a column: the cell of that column in the row above (the last row with something).
fn model_of(xml: &str, row: usize, col: usize) -> (Option<String>, bool) {
    let cell = Regex::new(&format!(r#"(?s)<c r="{}{}"(?P<attrs>[^>]*?)(?:/>|>(?P<body>.*?)</c>)"#, col_letters(col), row)).unwrap();
    match cell.captures(xml) {
        Some(c) => {
            let attrs = &c["attrs"];
            let style = Regex::new(r#"\bs="(\d+)""#).unwrap().captures(attrs).map(|s| s[1].to_owned());
            let numeric = !attrs.contains(" t=") && c.name("body").is_some_and(|b| b.as_str().contains("<v>"));
            (style, numeric)
        }
        None => (None, false),
    }
}

/// Applies the edit to the Excel at `path`, keeping a copy in `backups`. Ok: what was done, to tell the person.
pub fn apply_to(path: &Path, edit: &Edit, columns: &[(String, String)], backups: &Path) -> Result<String, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    if ext != "xlsx" && ext != "xlsm" {
        return Err("só sei escrever em ficheiros .xlsx; este é de outro tipo".into());
    }
    if !path.exists() {
        return Err("o ficheiro Excel já não está nesse sítio".into());
    }
    // Open in Excel: it keeps ~$name.xlsx next to the file and locks the file itself.
    let lock = path.with_file_name(format!("~${}", path.file_name().and_then(|n| n.to_str()).unwrap_or_default()));
    if lock.exists() || fs::OpenOptions::new().write(true).open(path).is_err() {
        return Err("o Excel está aberto neste ficheiro (ou alguém o está a editar): fecha-o e carrega outra vez em Aplicar".into());
    }
    let sheet = read_sheet(path)?;
    let name_col = sheet.column("nome", columns).or_else(|_| sheet.headers.first().map(|(_, c)| *c).ok_or("sem colunas".to_owned()))?;
    let new_line = edit.who.eq_ignore_ascii_case("nova");
    let row = if new_line {
        sheet.last_row + 1
    } else {
        let who = edit.who.to_lowercase();
        let found: Vec<usize> = sheet.rows.iter().filter(|(r, c)| *r > sheet.header_row && c.iter().any(|(j, t)| *j == name_col && t.to_lowercase() == who)).map(|(r, _)| *r).collect();
        match found.as_slice() {
            [r] => *r,
            [] => return Err(format!("não encontrei \"{}\" na coluna dos nomes; se é uma pessoa nova, usa uma linha nova", edit.who)),
            _ => return Err(format!("há mais de uma linha com \"{}\"; diz-me qual (por exemplo com o nome completo)", edit.who)),
        }
    };
    let mut cells = Vec::new();
    for (k, v) in &edit.cells {
        cells.push((sheet.column(k, columns)?, v.clone(), false));
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "o ficheiro não parece um .xlsx válido".to_owned())?;
    let sheet_path = first_sheet_path(&mut zip)?;
    let mut xml = String::new();
    zip.by_name(&sheet_path).map_err(|_| "não encontrei a folha no ficheiro".to_owned())?.read_to_string(&mut xml).map_err(|e| e.to_string())?;
    let above = if new_line { sheet.last_row } else { row };
    let out = put_cells(&xml, row, &cells, &|col| model_of(&xml, above, col))?;
    // A new last line also moves the sheet's declared size.
    let out = if new_line {
        Regex::new(r#"<dimension ref="([A-Z]+\d+):([A-Z]+)\d+""#).unwrap().replace(&out, |c: &regex::Captures| format!("<dimension ref=\"{}:{}{row}\"", &c[1], &c[2])).into_owned()
    } else {
        out
    };
    // The copy first, then the new file next to the old one, then it replaces it.
    fs::create_dir_all(backups).map_err(|e| e.to_string())?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("excel");
    let copy = backups.join(format!("{stem}-{}.{ext}", chrono::Local::now().format("%Y%m%d-%H%M%S%3f")));
    fs::copy(path, &copy).map_err(|e| format!("não consegui guardar a cópia de segurança: {e}"))?;
    let tmp = path.with_extension(format!("{ext}.jarvis-tmp"));
    let result = (|| -> Result<(), String> {
        let mut w = zip::ZipWriter::new(fs::File::create(&tmp).map_err(|e| e.to_string())?);
        for i in 0..zip.len() {
            let f = zip.by_index_raw(i).map_err(|e| e.to_string())?;
            if f.name().is_ok_and(|n| n == sheet_path.as_str()) {
                let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                w.start_file(&sheet_path, opts).map_err(|e| e.to_string())?;
                w.write_all(out.as_bytes()).map_err(|e| e.to_string())?;
            } else {
                w.raw_copy_file(f).map_err(|e| e.to_string())?;
            }
        }
        w.finish().map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| format!("não consegui substituir o ficheiro (está aberto?): {e}"))
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    // Keep the last 20 copies.
    let mut copies: Vec<PathBuf> = fs::read_dir(backups).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(stem))).collect();
    copies.sort();
    while copies.len() > 20 {
        let _ = fs::remove_file(copies.remove(0));
    }
    Ok(format!("Escrevi na linha {row} do Excel. Cópia do ficheiro antes da alteração: {}", copy.display()))
}

/// Applies the edit to the person's Excel (the one in "O meu processo"), if writing is switched on there.
pub fn apply(edit: &Edit) -> Result<String, String> {
    let p = crate::processo::load();
    if !p.excel_write {
        return Err("a escrita no Excel está desligada (liga-a em O meu processo → O meu Excel)".into());
    }
    if p.excel.trim().is_empty() {
        return Err("ainda não disseste qual é o ficheiro Excel (O meu processo)".into());
    }
    apply_to(Path::new(&p.excel), edit, &p.columns, &crate::eu::dir().join("copias"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_xlsx(path: &Path) {
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        let files = [
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Candidatos" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C3"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Nome</t></is></c><c r="B1" t="inlineStr"><is><t>Ponto de situação</t></is></c><c r="C1" t="inlineStr"><is><t>Data de contacto</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Rui Costa</t></is></c><c r="B2" t="inlineStr"><is><t>Agendamento</t></is></c><c r="C2" s="1"><v>46000</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Ana Silva</t></is></c><c r="B3"/><c r="C3" s="1"><v>46001</v></c></row></sheetData></worksheet>"#),
        ];
        for (n, c) in files {
            w.start_file(n, o).unwrap();
            w.write_all(c.as_bytes()).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn writes_only_the_asked_cells_and_keeps_a_copy() {
        let dir = std::env::temp_dir().join(format!("jarvis-xlsx-edit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Candidatos.xlsx");
        make_xlsx(&file);
        let cols = vec![("nome".to_owned(), "Nome".to_owned()), ("situacao".to_owned(), "Ponto de situação".to_owned()), ("contacto".to_owned(), "Data de contacto".to_owned())];
        let backups = dir.join("copias");

        // An existing line: its status changes, the rest of the line stays.
        let e = parse("ana silva", "situacao=Entrevista; contacto=2026-11-20").unwrap();
        apply_to(&file, &e, &cols, &backups).unwrap();
        // A new line goes after the last one, with the date as a date (the style of the cell above).
        let e = parse("nova", "nome=Joana Reis; situacao=Contactada; contacto=21/11/2026").unwrap();
        apply_to(&file, &e, &cols, &backups).unwrap();

        let text = crate::processo::read_excel(file.to_str().unwrap()).unwrap();
        let (d1, d2) = (date_serial("2026-11-20").unwrap().to_string(), date_serial("2026-11-21").unwrap().to_string());
        assert!(text.contains("Rui Costa | Agendamento"), "{text}");
        assert!(text.contains("Ana Silva | Entrevista"), "{text}");
        assert!(text.contains("Joana Reis | Contactada"), "{text}");
        assert!(text.contains(&d1) && text.contains(&d2), "dates stay numbers: {text}");
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 2);

        // Unknown people and columns are refused, nothing is written.
        assert!(apply_to(&file, &parse("Maria", "situacao=X").unwrap(), &cols, &backups).is_err());
        assert!(apply_to(&file, &parse("Ana Silva", "cor=azul").unwrap(), &cols, &backups).is_err());
        // Not an .xlsx: refused.
        assert!(apply_to(&dir.join("a.csv"), &parse("nova", "nome=X").unwrap(), &cols, &backups).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_mark_is_parsed() {
        assert!(parse("", "a=b").is_none() && parse("nova", "sem igual").is_none());
        let e = parse("Ana", "Situacao = Entrevista ; contacto=2026-11-20").unwrap();
        assert_eq!(e.cells, [("situacao".to_owned(), "Entrevista".to_owned()), ("contacto".to_owned(), "2026-11-20".to_owned())]);
        assert_eq!(col_letters(0), "A");
        assert_eq!(col_letters(26), "AA");
        assert_eq!(col_index("AB"), 27);
    }
}
