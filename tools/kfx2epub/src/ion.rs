//! Minimal Amazon Ion binary reader, enough for KFX containers.

use std::collections::HashMap;

pub type Res<T> = Result<T, String>;

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub enum Ion {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Timestamp,
    Symbol(String),
    Str(String),
    Blob(Vec<u8>),
    List(Vec<Ion>),
    Struct(Vec<(String, Ion)>),
}

impl Ion {
    pub fn get(&self, key: &str) -> Option<&Ion> {
        match self {
            Ion::Struct(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Ion::Symbol(s) | Ion::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn list(&self) -> &[Ion] {
        match self {
            Ion::List(v) => v,
            _ => &[],
        }
    }
    pub fn int(&self) -> Option<i64> {
        match self {
            Ion::Int(i) => Some(*i),
            Ion::Float(f) => Some(*f as i64),
            _ => None,
        }
    }
    pub fn gs(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Ion::str)
    }
}

/// Symbol table: 1..=9 are Ion system symbols, then imported shared symbols
/// (YJ_symbols, named `$<id>` like the KFX tooling does), then local symbols.
pub struct Symtab {
    local_start: u64,
    locals: Vec<String>,
}

const SYSTEM: [&str; 10] = [
    "$0",
    "$ion",
    "$ion_1_0",
    "$ion_symbol_table",
    "name",
    "version",
    "imports",
    "symbols",
    "max_id",
    "$ion_shared_symbol_table",
];

impl Symtab {
    pub fn system() -> Self {
        Symtab { local_start: u64::MAX, locals: Vec::new() }
    }

    /// Build from a KFX "doc symbols" blob ($ion_symbol_table struct).
    pub fn from_doc_symbols(data: &[u8]) -> Res<Self> {
        let sys = Symtab::system();
        let vals = read_all(data, &sys)?;
        let table = vals.into_iter().next().ok_or("empty doc symbol table")?;
        let mut start = 10u64;
        for imp in table.get("imports").map(Ion::list).unwrap_or(&[]) {
            let max = imp.get("max_id").and_then(Ion::int).ok_or("import without max_id")?;
            start += max as u64;
        }
        let locals = table
            .get("symbols")
            .map(Ion::list)
            .unwrap_or(&[])
            .iter()
            .map(|s| s.str().unwrap_or("").to_string())
            .collect();
        Ok(Symtab { local_start: start, locals })
    }

    pub fn name(&self, id: u64) -> String {
        if id < 10 {
            return SYSTEM[id as usize].to_string();
        }
        if id >= self.local_start {
            if let Some(s) = self.locals.get((id - self.local_start) as usize) {
                return s.clone();
            }
        }
        format!("${id}")
    }
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
    syms: &'a Symtab,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Res<u8> {
        let b = *self.d.get(self.p).ok_or("unexpected end of Ion data")?;
        self.p += 1;
        Ok(b)
    }
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.d.len()).ok_or("Ion length out of range")?;
        let s = &self.d[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn varuint(&mut self) -> Res<u64> {
        let mut v = 0u64;
        for _ in 0..10 {
            let b = self.byte()?;
            v = (v << 7) | (b & 0x7f) as u64;
            if b & 0x80 != 0 {
                return Ok(v);
            }
        }
        Err("VarUInt too long".into())
    }
    fn varint(&mut self) -> Res<i64> {
        let first = self.byte()?;
        let neg = first & 0x40 != 0;
        let mut v = (first & 0x3f) as i64;
        let mut b = first;
        while b & 0x80 == 0 {
            b = self.byte()?;
            v = (v << 7) | (b & 0x7f) as i64;
        }
        Ok(if neg { -v } else { v })
    }

    /// Returns Ok(None) for NOP padding.
    fn value(&mut self) -> Res<Option<Ion>> {
        let td = self.byte()?;
        let (t, l) = (td >> 4, td & 0x0f);
        if l == 15 {
            return Ok(Some(Ion::Null));
        }
        if t == 1 {
            return Ok(Some(Ion::Bool(l == 1)));
        }
        let len = if l == 14 || (t == 0xD && l == 1) { self.varuint()? as usize } else { l as usize };
        let body = self.take(len)?;
        let sub = |d: &'a [u8]| Reader { d, p: 0, syms: self.syms };
        Ok(Some(match t {
            0 => return Ok(None),
            2 | 3 => {
                let mut v: u64 = 0;
                for b in body {
                    v = (v << 8) | *b as u64;
                }
                Ion::Int(if t == 3 { -(v as i64) } else { v as i64 })
            }
            4 => match len {
                0 => Ion::Float(0.0),
                4 => Ion::Float(f32::from_be_bytes(body.try_into().map_err(|_| "bad f32")?) as f64),
                8 => Ion::Float(f64::from_be_bytes(body.try_into().map_err(|_| "bad f64")?)),
                _ => return Err("bad float length".into()),
            },
            5 => {
                if len == 0 {
                    Ion::Float(0.0)
                } else {
                    let mut r = sub(body);
                    let exp = r.varint()?;
                    let rest = &body[r.p..];
                    let mut coef: i64 = 0;
                    let mut neg = false;
                    for (i, b) in rest.iter().enumerate() {
                        let mut b = *b;
                        if i == 0 {
                            neg = b & 0x80 != 0;
                            b &= 0x7f;
                        }
                        coef = (coef << 8) | b as i64;
                    }
                    let c = if neg { -coef } else { coef } as f64;
                    Ion::Float(c * 10f64.powi(exp as i32))
                }
            }
            6 => Ion::Timestamp,
            7 => {
                let mut v: u64 = 0;
                for b in body {
                    v = (v << 8) | *b as u64;
                }
                Ion::Symbol(self.syms.name(v))
            }
            8 => Ion::Str(String::from_utf8_lossy(body).into_owned()),
            9 | 0xA => Ion::Blob(body.to_vec()),
            0xB | 0xC => {
                let mut r = sub(body);
                let mut out = Vec::new();
                while r.p < body.len() {
                    if let Some(v) = r.value()? {
                        out.push(v);
                    }
                }
                Ion::List(out)
            }
            0xD => {
                let mut r = sub(body);
                let mut out = Vec::new();
                while r.p < body.len() {
                    let fid = r.varuint()?;
                    if let Some(v) = r.value()? {
                        out.push((self.syms.name(fid), v));
                    }
                }
                Ion::Struct(out)
            }
            0xE => {
                let mut r = sub(body);
                let alen = r.varuint()? as usize;
                r.take(alen)?;
                return r.value();
            }
            _ => return Err(format!("unsupported Ion type 0x{t:x}")),
        }))
    }
}

/// Read all top-level values, skipping Ion version markers.
pub fn read_all(data: &[u8], syms: &Symtab) -> Res<Vec<Ion>> {
    let mut r = Reader { d: data, p: 0, syms };
    let mut out = Vec::new();
    while r.p < data.len() {
        if data[r.p..].starts_with(&[0xE0, 0x01, 0x00, 0xEA]) {
            r.p += 4;
            continue;
        }
        if let Some(v) = r.value()? {
            out.push(v);
        }
    }
    Ok(out)
}

/// Fragments keyed by type then id, in container order.
#[derive(Default)]
pub struct Frags {
    pub list: Vec<(String, String, Ion)>,
    by_key: HashMap<(String, String), usize>,
    by_id: HashMap<String, Vec<usize>>,
}

impl Frags {
    pub fn insert(&mut self, ty: String, id: String, v: Ion) {
        let idx = self.list.len();
        self.by_key.entry((ty.clone(), id.clone())).or_insert(idx);
        self.by_id.entry(id.clone()).or_default().push(idx);
        self.list.push((ty, id, v));
    }
    pub fn get(&self, ty: &str, id: &str) -> Option<&Ion> {
        self.by_key.get(&(ty.to_string(), id.to_string())).map(|i| &self.list[*i].2)
    }
    pub fn of_type<'s>(&'s self, ty: &'s str) -> impl Iterator<Item = (&'s str, &'s Ion)> + 's {
        self.list.iter().filter(move |(t, _, _)| t == ty).map(|(_, id, v)| (id.as_str(), v))
    }
    /// Any non-text fragment with this id (used for symbol references inside content lists).
    pub fn by_id(&self, id: &str) -> Option<&Ion> {
        self.by_id.get(id)?.iter().map(|i| &self.list[*i]).find(|(t, _, _)| t != "$145").map(|f| &f.2)
    }
}
