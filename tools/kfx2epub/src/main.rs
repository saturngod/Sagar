//! kfx2epub — temporary test tool. Converts a DRM-free KFX (.kfx or .kfx-zip)
//! into a simple EPUB 3 so it can be imported into Sagar.
//!
//! Usage:
//!   cargo run --release -- <book.kfx|book.kfx-zip> [out.epub]
//!   cargo run --release -- --dump <book.kfx>     # list fragment types (debug)
//!
//! Best effort: text, headings, lists, images, links, TOC and basic metadata.
//! Styling, tables and fixed-layout pages are not reproduced.

mod ion;
mod kfx;
#[cfg(test)]
mod tests;

use ion::{Frags, Ion, Res};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

const LINK: char = '\u{1}';

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Res<()> {
    let (dump, rest): (bool, Vec<&String>) = (
        args.iter().any(|a| a == "--dump"),
        args.iter().filter(|a| *a != "--dump").collect(),
    );
    let input = PathBuf::from(rest.first().ok_or("usage: kfx2epub [--dump] <book.kfx> [out.epub]")?);
    let data = std::fs::read(&input).map_err(|e| format!("read {}: {e}", input.display()))?;
    let frags = kfx::load(&data)?;

    if dump {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (t, _, _) in &frags.list {
            *counts.entry(t).or_default() += 1;
        }
        for (t, n) in &counts {
            println!("{t}: {n}");
        }
        for (t, id, v) in frags.list.iter().filter(|(t, _, _)| !["$417", "$418", "$145"].contains(&t.as_str())).take(40) {
            let s = format!("{v:?}");
            println!("--- {t} {id}\n{}", &s[..s.len().min(600)]);
        }
        return Ok(());
    }

    let output = rest.get(1).map(PathBuf::from).unwrap_or_else(|| input.with_extension("epub"));
    let book = Conv::new(&frags).convert()?;
    write_epub(&book, &output)?;
    println!(
        "wrote {} ({} sections, {} images, {} toc entries)",
        output.display(),
        book.sections.len(),
        book.images.len(),
        book.toc.len()
    );
    Ok(())
}

// ---------------------------------------------------------------- conversion

struct NavPoint {
    label: String,
    href: String,
    children: Vec<NavPoint>,
}

struct Book {
    title: String,
    authors: Vec<String>,
    lang: String,
    publisher: Option<String>,
    ident: String,
    cover: Option<String>,
    sections: Vec<(String, String)>, // (file name, xhtml body)
    images: Vec<(String, String, Vec<u8>)>, // (path, mime, bytes)
    toc: Vec<NavPoint>,
}

struct Conv<'a> {
    f: &'a Frags,
    eid_file: HashMap<i64, String>,
    images: Vec<(String, String, Vec<u8>)>,
    image_by_res: HashMap<String, Option<String>>,
    cur_file: String,
    stories: HashSet<String>,
    section_titles: Vec<Option<String>>,
    first_text: Option<String>,
}

impl<'a> Conv<'a> {
    fn new(f: &'a Frags) -> Self {
        Conv {
            f,
            eid_file: HashMap::new(),
            images: Vec::new(),
            image_by_res: HashMap::new(),
            cur_file: String::new(),
            stories: HashSet::new(),
            section_titles: Vec::new(),
            first_text: None,
        }
    }

    fn deref(&self, v: &'a Ion) -> Option<&'a Ion> {
        match v {
            Ion::Symbol(s) | Ion::Str(s) => self.f.by_id(s),
            Ion::Struct(_) => Some(v),
            _ => None,
        }
    }

    fn reading_order(&self) -> Vec<String> {
        let from = |v: &Ion| -> Vec<String> {
            v.get("$169")
                .and_then(|ro| ro.list().first())
                .map(|ro| ro.get("$170").map(Ion::list).unwrap_or(&[]).iter().filter_map(|s| s.str().map(String::from)).collect())
                .unwrap_or_default()
        };
        for ty in ["$538", "$258"] {
            for (_, v) in self.f.of_type(ty) {
                let order = from(v);
                if !order.is_empty() {
                    return order;
                }
            }
        }
        self.f.of_type("$260").map(|(id, _)| id.to_string()).collect()
    }

    fn convert(mut self) -> Res<Book> {
        let order = self.reading_order();
        if order.is_empty() {
            return Err("no sections found in reading order".into());
        }
        let mut sections = Vec::new();
        for (i, name) in order.iter().enumerate() {
            self.cur_file = format!("s{:04}.xhtml", i + 1);
            self.stories.clear();
            self.first_text = None;
            let mut body = String::new();
            let sec = self.f.get("$260", name).or_else(|| self.f.by_id(name));
            if let Some(sec) = sec {
                let templates = sec.get("$141").map(Ion::list).unwrap_or(&[]);
                if templates.is_empty() {
                    self.render(sec, &mut body, 0);
                }
                for t in templates {
                    if let Some(t) = self.deref(t) {
                        self.render(t, &mut body, 0);
                    }
                }
            } else {
                eprintln!("warning: section {name} not found");
            }
            self.section_titles.push(self.first_text.take());
            sections.push((self.cur_file.clone(), body));
        }

        // Resolve link placeholders now that every element id is known.
        for (_, body) in &mut sections {
            *body = self.resolve_links(body);
        }

        let mut toc = self.kfx_toc();
        if toc.is_empty() {
            toc = sections
                .iter()
                .zip(&self.section_titles)
                .enumerate()
                .map(|(i, ((file, _), t))| NavPoint {
                    label: t.clone().unwrap_or_else(|| format!("Section {}", i + 1)),
                    href: format!("text/{file}"),
                    children: vec![],
                })
                .collect();
        }

        let meta = self.metadata();
        let title = meta.get("title").and_then(|v| v.first().cloned()).or_else(|| {
            self.f.of_type("$258").find_map(|(_, v)| v.gs("$153").map(String::from))
        });
        let cover = meta.get("cover_image").and_then(|v| v.first()).and_then(|r| self.image(r));
        Ok(Book {
            title: title.unwrap_or_else(|| "Untitled".into()),
            authors: meta.get("author").cloned().unwrap_or_default(),
            lang: meta.get("language").and_then(|v| v.first().cloned()).unwrap_or_else(|| "en".into()),
            publisher: meta.get("publisher").and_then(|v| v.first().cloned()),
            ident: meta
                .get("ASIN")
                .or_else(|| meta.get("asset_id"))
                .and_then(|v| v.first().cloned())
                .unwrap_or_else(|| format!("urn:kfx2epub:{:016x}", fnv(&format!("{:?}", order)))),
            cover,
            sections,
            images: self.images,
            toc,
        })
    }

    fn metadata(&self) -> HashMap<String, Vec<String>> {
        let mut m: HashMap<String, Vec<String>> = HashMap::new();
        for (_, bm) in self.f.of_type("$490") {
            for cat in bm.get("$491").map(Ion::list).unwrap_or(&[]) {
                for kv in cat.get("$258").map(Ion::list).unwrap_or(&[]) {
                    if let (Some(k), Some(v)) = (kv.gs("$492"), kv.get("$307")) {
                        let v = match v {
                            Ion::Int(i) => i.to_string(),
                            other => other.str().unwrap_or_default().to_string(),
                        };
                        if !v.is_empty() {
                            m.entry(k.to_string()).or_default().push(v);
                        }
                    }
                }
            }
        }
        m
    }

    fn text_of(&self, item: &Ion) -> Option<String> {
        match item.get("$145")? {
            Ion::Str(s) => Some(s.clone()),
            r @ Ion::Struct(_) => {
                let name = r.gs("name")?;
                let idx = r.get("$403").and_then(Ion::int)? as usize;
                self.f.get("$145", name)?.get("$146")?.list().get(idx)?.str().map(String::from)
            }
            _ => None,
        }
    }

    /// Escape text and wrap linked spans with placeholder hrefs.
    fn render_text(&self, text: &str, item: &Ion) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut links: Vec<(usize, usize, &str)> = item
            .get("$142")
            .map(Ion::list)
            .unwrap_or(&[])
            .iter()
            .filter_map(|ev| {
                let anchor = ev.gs("$179")?;
                let start = ev.get("$143").and_then(Ion::int).unwrap_or(0).max(0) as usize;
                let len = ev.get("$144").and_then(Ion::int).unwrap_or(0).max(0) as usize;
                Some((start.min(chars.len()), (start + len).min(chars.len()), anchor))
            })
            .collect();
        links.sort_by_key(|l| l.0);
        let mut out = String::new();
        let mut pos = 0;
        let seg = |s: &[char]| esc(&s.iter().collect::<String>()).replace('\n', "<br/>");
        for (s, e, anchor) in links {
            if s < pos || e <= s {
                continue;
            }
            out += &seg(&chars[pos..s]);
            out += &format!("<a href=\"{LINK}{}{LINK}\">{}</a>", esc(anchor), seg(&chars[s..e]));
            pos = e;
        }
        out += &seg(&chars[pos..]);
        out
    }

    fn render(&mut self, item: &'a Ion, out: &mut String, depth: usize) {
        if depth > 200 {
            return;
        }
        let ty = item.gs("$159").unwrap_or("");
        let id_attr = match item.get("$155").and_then(Ion::int) {
            Some(eid) => {
                self.eid_file.entry(eid).or_insert_with(|| self.cur_file.clone());
                format!(" id=\"e{eid}\"")
            }
            None => String::new(),
        };
        let text = self.text_of(item);
        if self.first_text.is_none() {
            if let Some(t) = text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                self.first_text = Some(t.chars().take(80).collect());
            }
        }

        if ty == "$271" {
            if let Some(src) = item.gs("$175").and_then(|r| self.image(r)) {
                *out += &format!("<img{id_attr} src=\"../{}\" alt=\"\"/>\n", esc(&src));
            }
            return;
        }

        let level = item.get("$790").and_then(Ion::int).filter(|l| (1..=6).contains(l));
        let (open, close) = match (ty, level) {
            (_, Some(l)) => (format!("<h{l}{id_attr}>"), format!("</h{l}>\n")),
            ("$276", _) => (format!("<ul{id_attr}>\n"), "</ul>\n".to_string()),
            ("$277", _) => (format!("<li{id_attr}>"), "</li>\n".to_string()),
            ("$269", _) => (format!("<p{id_attr}>"), "</p>\n".to_string()),
            _ => (format!("<div{id_attr}>\n"), "</div>\n".to_string()),
        };
        let children = item.get("$146").map(Ion::list).unwrap_or(&[]);
        let story = item.gs("$176").filter(|s| self.stories.insert(s.to_string())).and_then(|s| self.f.get("$259", s));
        let has_blocks = !children.is_empty() || story.is_some();

        if text.is_none() && !has_blocks {
            if !id_attr.is_empty() {
                *out += &format!("<span{id_attr}></span>\n");
            }
            return;
        }
        // Text-bearing paragraphs/headings must not contain block children.
        let inline_tag = ty == "$269" || level.is_some();
        *out += &open;
        if let Some(t) = &text {
            if inline_tag || ty == "$277" {
                *out += &self.render_text(t, item);
            } else {
                *out += &format!("<p>{}</p>\n", self.render_text(t, item));
            }
        }
        if inline_tag {
            *out += &close;
        }
        let in_list = ty == "$276";
        for c in children.iter().chain(story.map(|s| s.get("$146").map(Ion::list).unwrap_or(&[])).unwrap_or(&[])) {
            if let Some(c) = self.deref(c) {
                if in_list && c.gs("$159") != Some("$277") {
                    *out += "<li>";
                    self.render(c, out, depth + 1);
                    *out += "</li>\n";
                } else {
                    self.render(c, out, depth + 1);
                }
            }
        }
        if !inline_tag {
            *out += &close;
        }
    }

    /// Resource name -> path inside OEBPS (e.g. "images/rsrc1.jpg").
    fn image(&mut self, res: &str) -> Option<String> {
        if let Some(p) = self.image_by_res.get(res) {
            return p.clone();
        }
        let path = (|| {
            let ext = self.f.get("$164", res)?;
            let loc = ext.gs("$165")?;
            let Ion::Blob(bytes) = self.f.get("$417", loc).or_else(|| self.f.get("$418", loc))? else {
                return None;
            };
            let (e, mime) = if bytes.starts_with(&[0xFF, 0xD8]) {
                ("jpg", "image/jpeg")
            } else if bytes.starts_with(b"\x89PNG") {
                ("png", "image/png")
            } else if bytes.starts_with(b"GIF8") {
                ("gif", "image/gif")
            } else if bytes.windows(4).take(512).any(|w| w == b"<svg") {
                ("svg", "image/svg+xml")
            } else {
                eprintln!("warning: unsupported image format for resource {res}");
                return None;
            };
            let name: String = res.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
            let path = format!("images/{name}.{e}");
            self.images.push((path.clone(), mime.into(), bytes.clone()));
            Some(path)
        })();
        self.image_by_res.insert(res.to_string(), path.clone());
        path
    }

    fn href_for_eid(&self, eid: i64) -> Option<String> {
        self.eid_file.get(&eid).map(|f| format!("{f}#e{eid}"))
    }

    fn resolve_links(&self, body: &str) -> String {
        let mut out = String::with_capacity(body.len());
        for (i, part) in body.split(LINK).enumerate() {
            if i % 2 == 0 {
                out += part;
                continue;
            }
            let anchor = unesc(part);
            let href = self.f.get("$266", &anchor).and_then(|a| {
                if let Some(uri) = a.gs("$186") {
                    return Some(uri.to_string());
                }
                self.href_for_eid(a.get("$183")?.get("$155")?.int()?)
            });
            out += &esc(&href.unwrap_or_else(|| "#".into()));
        }
        out
    }

    fn nav_unit(&self, u: &'a Ion, depth: usize) -> Option<NavPoint> {
        let u = self.deref(u)?;
        let label = u.get("$241").and_then(|r| r.gs("$244")).unwrap_or("").trim().to_string();
        let eid = u.get("$246").and_then(|t| t.get("$155")).and_then(Ion::int);
        let children: Vec<NavPoint> = if depth < 20 {
            u.get("$247").map(Ion::list).unwrap_or(&[]).iter().filter_map(|c| self.nav_unit(c, depth + 1)).collect()
        } else {
            vec![]
        };
        let href = eid.and_then(|e| self.href_for_eid(e)).map(|h| format!("text/{h}"));
        // An entry without a usable target still keeps its children.
        let href = href.or_else(|| children.first().map(|c| c.href.clone()))?;
        let label = if label.is_empty() { "…".to_string() } else { label };
        Some(NavPoint { label, href, children })
    }

    fn kfx_toc(&self) -> Vec<NavPoint> {
        let mut containers: Vec<&Ion> = Vec::new();
        for (_, bn) in self.f.of_type("$389") {
            let ros: Vec<&Ion> = match bn {
                Ion::List(v) => v.iter().collect(),
                other => vec![other],
            };
            for ro in ros {
                for c in ro.get("$392").map(Ion::list).unwrap_or(&[]) {
                    if let Some(c) = self.deref(c) {
                        containers.push(c);
                    }
                }
            }
        }
        if containers.is_empty() {
            containers = self.f.of_type("$391").map(|(_, v)| v).collect();
        }
        containers
            .into_iter()
            .find(|c| c.gs("$235") == Some("$212"))
            .map(|c| c.get("$247").map(Ion::list).unwrap_or(&[]).iter().filter_map(|u| self.nav_unit(u, 0)).collect())
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------- EPUB output

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o += "&amp;",
            '<' => o += "&lt;",
            '>' => o += "&gt;",
            '"' => o += "&quot;",
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => o.push(c),
        }
    }
    o
}

fn unesc(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&gt;", ">").replace("&lt;", "<").replace("&amp;", "&")
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn nav_ol(points: &[NavPoint], out: &mut String) {
    *out += "<ol>\n";
    for p in points {
        *out += &format!("<li><a href=\"{}\">{}</a>", esc(&p.href), esc(&p.label));
        if !p.children.is_empty() {
            nav_ol(&p.children, out);
        }
        *out += "</li>\n";
    }
    *out += "</ol>\n";
}

fn xhtml(title: &str, lang: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\">\n<head><meta charset=\"utf-8\"/><title>{t}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"../style.css\"/></head>\n<body>\n{body}</body>\n</html>\n",
        l = esc(lang),
        t = esc(title)
    )
}

fn write_epub(b: &Book, out: &Path) -> Res<()> {
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let tmp = out.with_extension("epub.tmp");
    let file = File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    let mut z = zip::ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let put = |z: &mut zip::ZipWriter<File>, name: &str, data: &[u8], opt| -> Res<()> {
        z.start_file(name, opt).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())
    };

    put(&mut z, "mimetype", b"application/epub+zip", stored)?;
    put(
        &mut z,
        "META-INF/container.xml",
        br#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>
"#,
        deflate,
    )?;
    put(&mut z, "OEBPS/style.css", b"body{line-height:1.5}img{max-width:100%}\n", deflate)?;

    let mut manifest = String::from(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n    <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n",
    );
    let mut spine = String::new();
    for (i, (file, body)) in b.sections.iter().enumerate() {
        put(&mut z, &format!("OEBPS/text/{file}"), xhtml(&b.title, &b.lang, body).as_bytes(), deflate)?;
        manifest += &format!("    <item id=\"s{}\" href=\"text/{file}\" media-type=\"application/xhtml+xml\"/>\n", i + 1);
        spine += &format!("    <itemref idref=\"s{}\"/>\n", i + 1);
    }
    for (i, (path, mime, bytes)) in b.images.iter().enumerate() {
        put(&mut z, &format!("OEBPS/{path}"), bytes, stored)?;
        let props = if b.cover.as_deref() == Some(path) { " properties=\"cover-image\"" } else { "" };
        manifest += &format!("    <item id=\"img{}\" href=\"{}\" media-type=\"{mime}\"{props}/>\n", i + 1, esc(path));
    }

    let mut nav = String::from("<nav epub:type=\"toc\" id=\"toc\"><h1>Contents</h1>\n");
    nav_ol(&b.toc, &mut nav);
    nav += "</nav>\n";
    let nav_doc = xhtml(&b.title, &b.lang, &nav).replace("../style.css", "style.css");
    put(&mut z, "OEBPS/nav.xhtml", nav_doc.as_bytes(), deflate)?;

    let mut meta = format!(
        "    <dc:identifier id=\"bookid\">{}</dc:identifier>\n    <dc:title>{}</dc:title>\n    <dc:language>{}</dc:language>\n    <meta property=\"dcterms:modified\">{}</meta>\n",
        esc(&b.ident),
        esc(&b.title),
        esc(&b.lang),
        now_iso()
    );
    for a in &b.authors {
        meta += &format!("    <dc:creator>{}</dc:creator>\n", esc(a));
    }
    if let Some(p) = &b.publisher {
        meta += &format!("    <dc:publisher>{}</dc:publisher>\n", esc(p));
    }
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n{meta}  </metadata>\n  <manifest>\n{manifest}  </manifest>\n  <spine>\n{spine}  </spine>\n</package>\n"
    );
    put(&mut z, "OEBPS/content.opf", opf.as_bytes(), deflate)?;
    z.finish().map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, out).map_err(|e| format!("move to {}: {e}", out.display()))?;
    Ok(())
}
