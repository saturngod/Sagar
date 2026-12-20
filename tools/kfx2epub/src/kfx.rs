//! KFX container ("CONT") reader. DRM-protected books are refused.

use crate::ion::{read_all, Frags, Ion, Res, Symtab};
use std::io::{Cursor, Read};

const RAW_TYPES: [&str; 2] = ["$417", "$418"];

fn u16le(d: &[u8], p: usize) -> Res<u16> {
    d.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "truncated header".into())
}
fn u32le(d: &[u8], p: usize) -> Res<u32> {
    d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "truncated header".into())
}
fn u64le(d: &[u8], p: usize) -> Res<u64> {
    d.get(p..p + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "truncated header".into())
}
fn slice(d: &[u8], off: u64, len: u64) -> Res<&[u8]> {
    let (o, l) = (off as usize, len as usize);
    o.checked_add(l).and_then(|e| d.get(o..e)).ok_or_else(|| "offset out of range".into())
}

fn is_drm(d: &[u8]) -> bool {
    d.windows(6).take(64).any(|w| w == b"DRMION")
}

/// Load a .kfx (single CONT file) or .kfx-zip (zip of CONT files).
pub fn load(data: &[u8]) -> Res<Frags> {
    let mut frags = Frags::default();
    if data.starts_with(b"CONT") {
        parse_container(data, &mut frags)?;
    } else if data.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
        let mut found = 0;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
            if f.size() > 512 * 1024 * 1024 {
                return Err("zip entry too large".into());
            }
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            if buf.starts_with(b"CONT") {
                parse_container(&buf, &mut frags)?;
                found += 1;
            } else if is_drm(&buf) {
                return Err("DRM-protected KFX is not supported".into());
            }
        }
        if found == 0 {
            return Err("zip contains no KFX containers".into());
        }
    } else if is_drm(data) {
        return Err("DRM-protected KFX is not supported".into());
    } else {
        return Err("not a KFX container (missing CONT signature)".into());
    }
    Ok(frags)
}

fn parse_container(d: &[u8], frags: &mut Frags) -> Res<()> {
    let _version = u16le(d, 4)?;
    let header_len = u32le(d, 6)? as u64;
    let ci_off = u32le(d, 10)? as u64;
    let ci_len = u32le(d, 14)? as u64;
    let info = read_all(slice(d, ci_off, ci_len)?, &Symtab::system())?
        .into_iter()
        .next()
        .ok_or("missing container info")?;
    let num = |k: &str| info.get(k).and_then(Ion::int).unwrap_or(0) as u64;

    if num("$410") != 0 {
        return Err("compressed KFX containers are not supported".into());
    }
    if num("$411") != 0 {
        return Err("DRM-protected KFX is not supported".into());
    }

    let syms = match num("$416") {
        0 => Symtab::system(),
        len => Symtab::from_doc_symbols(slice(d, num("$415"), len)?)?,
    };

    let index = slice(d, num("$413"), num("$414"))?;
    for e in index.chunks_exact(24) {
        let id = syms.name(u32le(e, 0)? as u64);
        let ty = syms.name(u32le(e, 4)? as u64);
        let ent = slice(d, header_len + u64le(e, 8)?, u64le(e, 16)?)?;
        if !ent.starts_with(b"ENTY") {
            return Err(format!("entity {id} missing ENTY signature"));
        }
        let hlen = u32le(ent, 6)? as usize;
        let payload = ent.get(hlen..).ok_or("bad entity header length")?;
        if is_drm(payload) {
            return Err("DRM-protected KFX is not supported".into());
        }
        let value = if RAW_TYPES.contains(&ty.as_str()) {
            Ion::Blob(payload.to_vec())
        } else {
            match read_all(payload, &syms) {
                Ok(v) => v.into_iter().next().unwrap_or(Ion::Null),
                Err(err) => {
                    eprintln!("warning: skipping fragment {ty}/{id}: {err}");
                    continue;
                }
            }
        };
        frags.insert(ty, id, value);
    }
    Ok(())
}
