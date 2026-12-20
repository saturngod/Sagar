//! Smoke test against a tiny synthetic KFX container built here.

use crate::{kfx, write_epub, Conv};
use std::io::Read;

fn varuint(mut n: u64) -> Vec<u8> {
    let mut v = vec![(n & 0x7f) as u8 | 0x80];
    n >>= 7;
    while n > 0 {
        v.insert(0, (n & 0x7f) as u8);
        n >>= 7;
    }
    v
}
fn tlv(t: u8, body: Vec<u8>) -> Vec<u8> {
    let mut v = if body.len() < 14 { vec![(t << 4) | body.len() as u8] } else { [vec![(t << 4) | 14], varuint(body.len() as u64)].concat() };
    v.extend(body);
    v
}
fn be(n: u64) -> Vec<u8> {
    let b = n.to_be_bytes();
    b[b.iter().position(|x| *x != 0).unwrap_or(8)..].to_vec()
}
fn int(n: u64) -> Vec<u8> { tlv(2, be(n)) }
fn sym(id: u64) -> Vec<u8> { tlv(7, be(id)) }
fn s(x: &str) -> Vec<u8> { tlv(8, x.as_bytes().to_vec()) }
fn list(items: Vec<Vec<u8>>) -> Vec<u8> { tlv(0xB, items.concat()) }
fn st(fields: Vec<(u64, Vec<u8>)>) -> Vec<u8> {
    tlv(0xD, fields.into_iter().flat_map(|(k, v)| [varuint(k), v].concat()).collect())
}

// local symbols
const SEC1: u64 = 852;
const STORY1: u64 = 853;
const TXT1: u64 = 854;
const ANC1: u64 = 855;
const RSRC1: u64 = 856;
const LOC1: u64 = 857;
const RO: u64 = 858;

pub fn synthetic_kfx() -> Vec<u8> {
    let doc_symbols = {
        let table = st(vec![
            (6, list(vec![st(vec![(4, s("YJ_symbols")), (5, int(10)), (8, int(842))])])),
            (7, list(["sec1", "story1", "txt1", "anc1", "rsrc1", "loc1", "ro"].iter().map(|x| s(x)).collect())),
        ]);
        let mut body = [varuint(1), varuint(3)].concat();
        body.extend(table);
        [vec![0xE0, 1, 0, 0xEA], tlv(0xE, body)].concat()
    };
    let png = b"\x89PNG\r\n\x1a\nfake".to_vec();
    let frags: Vec<(u64, u64, Vec<u8>)> = vec![
        (538, 538, st(vec![(169, list(vec![st(vec![(178, sym(RO)), (170, list(vec![sym(SEC1)]))])]))])),
        (SEC1, 260, st(vec![(174, sym(SEC1)), (141, list(vec![st(vec![(155, int(1)), (159, sym(270)), (176, sym(STORY1))])]))])),
        (STORY1, 259, st(vec![
            (176, sym(STORY1)),
            (146, list(vec![
                st(vec![(155, int(2)), (159, sym(269)), (790, int(1)), (145, st(vec![(4, sym(TXT1)), (403, int(0))]))]),
                st(vec![
                    (155, int(3)), (159, sym(269)),
                    (145, st(vec![(4, sym(TXT1)), (403, int(1))])),
                    (142, list(vec![st(vec![(143, int(0)), (144, int(4)), (179, sym(ANC1))])])),
                ]),
                st(vec![(155, int(4)), (159, sym(271)), (175, sym(RSRC1))]),
            ])),
        ])),
        (TXT1, 145, st(vec![(4, sym(TXT1)), (146, list(vec![s("Chapter One"), s("Link to start. မြန်မာ <&>")]))])),
        (ANC1, 266, st(vec![(180, sym(ANC1)), (183, st(vec![(155, int(2)), (143, int(0))]))])),
        (RSRC1, 164, st(vec![(175, sym(RSRC1)), (165, sym(LOC1))])),
        (LOC1, 417, png),
        (490, 490, st(vec![(491, list(vec![st(vec![
            (495, s("kindle_title_metadata")),
            (258, list(vec![
                st(vec![(492, s("title")), (307, s("Test Book"))]),
                st(vec![(492, s("author")), (307, s("A. Writer"))]),
                st(vec![(492, s("language")), (307, s("my"))]),
            ])),
        ])]))])),
        (389, 389, list(vec![st(vec![(178, sym(RO)), (392, list(vec![st(vec![
            (235, sym(212)),
            (247, list(vec![st(vec![(241, st(vec![(244, s("Chapter One"))])), (246, st(vec![(155, int(2))]))])])),
        ])]))])])),
    ];

    let header_len = 18u32;
    let mut entities = Vec::new();
    let mut index = Vec::new();
    for (id, ty, payload) in frags {
        let info = vec![0xD0u8];
        let mut e = b"ENTY".to_vec();
        e.extend(1u16.to_le_bytes());
        e.extend((10 + info.len() as u32).to_le_bytes());
        e.extend(info);
        if ty != 417 {
            e.extend([0xE0, 1, 0, 0xEA]);
        }
        e.extend(payload);
        index.extend((id as u32).to_le_bytes());
        index.extend((ty as u32).to_le_bytes());
        index.extend((entities.len() as u64).to_le_bytes());
        index.extend((e.len() as u64).to_le_bytes());
        entities.extend(e);
    }
    let idx_off = header_len as u64 + entities.len() as u64;
    let sym_off = idx_off + index.len() as u64;
    let ci_off = sym_off + doc_symbols.len() as u64;
    let ci = [vec![0xE0, 1, 0, 0xEA], st(vec![
        (409, s("CR!TEST")), (410, int(0)), (411, int(0)),
        (413, int(idx_off)), (414, int(index.len() as u64)),
        (415, int(sym_off)), (416, int(doc_symbols.len() as u64)),
    ])].concat();

    let mut out = b"CONT".to_vec();
    out.extend(2u16.to_le_bytes());
    out.extend(header_len.to_le_bytes());
    out.extend((ci_off as u32).to_le_bytes());
    out.extend((ci.len() as u32).to_le_bytes());
    out.extend(entities);
    out.extend(index);
    out.extend(doc_symbols);
    out.extend(ci);
    out
}

#[test]
fn converts_synthetic_kfx() {
    let data = synthetic_kfx();
    let dir = std::env::temp_dir().join(format!("kfx2epub-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("sample.kfx"), &data).unwrap();

    let frags = kfx::load(&data).unwrap();
    let book = Conv::new(&frags).convert().unwrap();
    let out = dir.join("sample.epub");
    write_epub(&book, &out).unwrap();

    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    assert_eq!(z.by_index(0).unwrap().name().unwrap(), "mimetype");
    let read = |z: &mut zip::ZipArchive<std::fs::File>, n: &str| {
        let mut s = String::new();
        z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let chap = read(&mut z, "OEBPS/text/s0001.xhtml");
    assert!(chap.contains("<h1 id=\"e2\">Chapter One</h1>"), "{chap}");
    assert!(chap.contains("<a href=\"s0001.xhtml#e2\">Link</a> to start. မြန်မာ &lt;&amp;&gt;"), "{chap}");
    assert!(chap.contains("src=\"../images/rsrc1.png\""), "{chap}");
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains("<dc:title>Test Book</dc:title>") && opf.contains("<dc:language>my</dc:language>"), "{opf}");
    let nav = read(&mut z, "OEBPS/nav.xhtml");
    assert!(nav.contains("<a href=\"text/s0001.xhtml#e2\">Chapter One</a>"), "{nav}");
    println!("sample files in {}", dir.display());
}
