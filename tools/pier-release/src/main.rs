//! Pier's release signing (minisign format, so `minisign -V` can check it too).
//!
//!   pier-release keygen <secret-key-file> <public-key-file>   asks for a password
//!   pier-release sign <secret-key-file> <file> <version>      writes <file>.minisig
//!   pier-release stamp-icon <exe> <ico>                       puts the icon into the exe

use std::fs::File;
use std::io::Write;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let r = match args.get(1).map(String::as_str) {
        Some("keygen") if args.len() == 4 => keygen(&args[2], &args[3]),
        Some("sign") if args.len() == 5 => sign(&args[2], &args[3], &args[4]),
        Some("stamp-icon") if args.len() == 4 => stamp_icon(&args[2], &args[3]),
        _ => Err("usage: pier-release keygen <secret-key> <public-key> | sign <secret-key> <file> <version> | stamp-icon <exe> <ico>".into()),
    };
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn keygen(secret: &str, public: &str) -> Result<(), String> {
    if Path::new(secret).exists() {
        return Err(format!("{secret} already exists; refusing to overwrite a signing key"));
    }
    if let Some(dir) = Path::new(secret).parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Asks for the password on the terminal (twice).
    let kp = minisign::KeyPair::generate_encrypted_keypair(None).map_err(|e| e.to_string())?;
    let sk = kp.sk.to_box(None).map_err(|e| e.to_string())?.to_string();
    let pk = kp.pk.to_box().map_err(|e| e.to_string())?.to_string();
    File::create(secret).and_then(|mut f| f.write_all(sk.as_bytes())).map_err(|e| e.to_string())?;
    std::fs::write(public, pk).map_err(|e| e.to_string())?;
    println!("Secret key: {secret}  (keep it private, never commit it)\nPublic key: {public}");
    Ok(())
}

/// The signed ("trusted") comment: which file and which version the signature is for. Pier
/// refuses a signature naming another version, so an old release can't be passed off as new.
fn signed_comment(file_name: &str, version: &str) -> String {
    format!("file:{file_name} version:{}", version.trim_start_matches('v'))
}

fn sign(secret: &str, file: &str, version: &str) -> Result<(), String> {
    let sk_box = minisign::SecretKeyBox::from_string(&std::fs::read_to_string(secret).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    // Asks for the password on the terminal.
    let sk = sk_box.into_secret_key(None).map_err(|e| e.to_string())?;
    let data = File::open(file).map_err(|e| e.to_string())?;
    let name = Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let sig = minisign::sign(None, &sk, data, Some(&signed_comment(&name, version)), None).map_err(|e| e.to_string())?;
    std::fs::write(format!("{file}.minisig"), sig.to_string()).map_err(|e| e.to_string())?;
    println!("Signed {file}");
    Ok(())
}

/// Adds the icon as the exe's first icon group, which Explorer and the Start menu show.
fn stamp_icon(exe: &str, ico: &str) -> Result<(), String> {
    use windows::Win32::System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW};
    use windows::core::{HSTRING, PCWSTR};
    let data = std::fs::read(ico).map_err(|e| e.to_string())?;
    let images = parse_ico(&data)?;
    // The group: the ICO header and entries, with a resource id in place of each file offset.
    let mut group = data[..6].to_vec();
    for (i, (entry, _)) in images.iter().enumerate() {
        group.extend(&entry[..12]);
        group.extend(((i + 1) as u16).to_le_bytes());
    }
    const RT_ICON: PCWSTR = PCWSTR(3 as *const u16);
    const RT_GROUP_ICON: PCWSTR = PCWSTR(14 as *const u16);
    const LANG: u16 = 0x0409;
    unsafe {
        let h = BeginUpdateResourceW(&HSTRING::from(exe), false).map_err(|e| e.to_string())?;
        let mut ok = true;
        for (i, (_, img)) in images.iter().enumerate() {
            ok &= UpdateResourceW(h, RT_ICON, PCWSTR((i + 1) as *const u16), LANG, Some(img.as_ptr().cast()), img.len() as u32).is_ok();
        }
        ok &= UpdateResourceW(h, RT_GROUP_ICON, PCWSTR(1 as *const u16), LANG, Some(group.as_ptr().cast()), group.len() as u32).is_ok();
        EndUpdateResourceW(h, !ok).map_err(|e| e.to_string())?;
        if !ok {
            return Err("could not write the icon into the exe".into());
        }
    }
    println!("Stamped {ico} into {exe}");
    Ok(())
}

/// Each image of an .ico file: its 16-byte directory entry and its bytes.
fn parse_ico(d: &[u8]) -> Result<Vec<(&[u8], &[u8])>, String> {
    let bad = || "not an .ico file".to_string();
    if d.len() < 6 || d[..4] != [0, 0, 1, 0] {
        return Err(bad());
    }
    let n = u16::from_le_bytes([d[4], d[5]]) as usize;
    (0..n)
        .map(|i| {
            let e = d.get(6 + 16 * i..22 + 16 * i).ok_or_else(bad)?;
            let len = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
            Ok((e, d.get(off..off + len).ok_or_else(bad)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// What this tool signs, Pier's verifier (minisign-verify) must accept, and nothing else.
    #[test]
    fn pier_accepts_what_this_signs() {
        let kp = minisign::KeyPair::generate_encrypted_keypair(Some("test".into())).unwrap();
        let pk_text = kp.pk.to_box().unwrap().to_string();
        // The same path as `keygen` then `sign`: the key is stored locked and unlocked with the password.
        let stored = kp.sk.to_box(None).unwrap().to_string();
        let sk = minisign::SecretKeyBox::from_string(&stored).unwrap().into_secret_key(Some("test".into())).unwrap();
        let data = b"pier.exe bytes";
        let sig = minisign::sign(None, &sk, std::io::Cursor::new(data), Some(&super::signed_comment("pier.exe", "v1.2.3")), None).unwrap().to_string();
        let pk = minisign_verify::PublicKey::decode(pk_text.trim()).unwrap();
        let s = minisign_verify::Signature::decode(&sig).unwrap();
        assert!(pk.verify(data, &s, false).is_ok());
        assert!(pk.verify(b"tampered", &s, false).is_err());
        // The format Pier's updater reads (update.rs, `signed_for`); change both together.
        assert_eq!(s.trusted_comment(), "file:pier.exe version:1.2.3");
    }

    #[test]
    fn reads_ico_files() {
        // Two images: 3 bytes at 38, 2 bytes at 41.
        let mut d = vec![0, 0, 1, 0, 2, 0];
        d.extend([16, 16, 0, 0, 1, 0, 32, 0, 3, 0, 0, 0, 38, 0, 0, 0]);
        d.extend([32, 32, 0, 0, 1, 0, 32, 0, 2, 0, 0, 0, 41, 0, 0, 0]);
        d.extend([1, 2, 3, 4, 5]);
        let imgs = super::parse_ico(&d).unwrap();
        assert_eq!(imgs[0].1, [1, 2, 3]);
        assert_eq!(imgs[1].1, [4, 5]);
        d.truncate(40);
        assert!(super::parse_ico(&d).is_err());
    }
}
