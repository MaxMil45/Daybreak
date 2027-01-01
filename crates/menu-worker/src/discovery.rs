//! Lists classic context-menu handlers. Reads the registry and file version details only; loads no handler.

use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_core::{GUID, HSTRING};
use windows_registry::{Key, CLASSES_ROOT, CURRENT_USER};

/// Bundled test handlers offered in the app. The other fixture modes exist for automated tests only.
const CONTROLLED: [(&str, u8, &str); 5] = [
    ("Steady", 1, "Takes about 70 ms and adds two entries."),
    ("Slow menu", 2, "Waits 700 ms while building its menu."),
    ("Failing", 4, "Returns an error during initialization."),
    ("Crashing", 5, "Crashes while building its menu."),
    ("Hanging", 6, "Never returns. Shows the watchdog stopping it."),
];

#[derive(Debug, Clone, Serialize)]
pub struct Handler {
    pub id: String,
    pub name: String,
    pub controlled: bool,
    pub note: Option<String>,
    /// Text the file states about itself. It is not a verified signature.
    pub company: Option<String>,
    pub product: Option<String>,
    pub version: Option<String>,
    /// File name only: a full path can contain a user name.
    pub file_name: Option<String>,
    pub arch: String,
    pub registered_for: Vec<String>,
    pub unsupported: Option<String>,
    #[serde(skip)]
    pub clsid: String,
}

pub fn controlled_clsid(mode: u8) -> String {
    format!("{{DA1B4EA0-0000-4000-8000-0000000000{mode:02X}}}")
}

fn controlled() -> impl Iterator<Item = Handler> {
    CONTROLLED.iter().map(|(name, mode, note)| Handler {
        id: format!("controlled:{mode}"),
        name: format!("{name} test handler"),
        controlled: true,
        note: Some((*note).into()),
        company: Some("Daybreak".into()),
        product: None,
        version: Some(env!("CARGO_PKG_VERSION").into()),
        file_name: Some("daybreak_test_handler.dll".into()),
        arch: "x64".into(),
        registered_for: vec![],
        unsupported: None,
        clsid: controlled_clsid(*mode),
    })
}

fn text(key: &Key, name: &str) -> Option<String> {
    key.get_string(name).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}
fn guid(text: &str) -> Option<String> {
    let inner = text.trim().trim_matches(['{', '}']);
    if inner.len() != 36 || !inner.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }) {
        return None;
    }
    GUID::try_from(inner).ok().map(|_| format!("{{{}}}", inner.to_ascii_uppercase()))
}

fn expand(path: &str) -> String {
    let source = HSTRING::from(path);
    unsafe {
        let size = ExpandEnvironmentStringsW(&source, None);
        let mut buffer = vec![0u16; size as usize];
        let written = ExpandEnvironmentStringsW(&source, Some(&mut buffer)) as usize;
        if written == 0 || written > buffer.len() { path.into() } else { String::from_utf16_lossy(&buffer[..written - 1]) }
    }
}

fn resolve(raw: &str) -> PathBuf {
    let path = PathBuf::from(expand(raw).trim().trim_matches('"'));
    if path.is_absolute() {
        path
    } else {
        Path::new(&std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join(path)
    }
}

/// Company, product and version as stated in the file's version resource.
fn version_info(path: &Path) -> (Option<String>, Option<String>, Option<String>) {
    let name = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        let mut data = vec![0u8; size as usize];
        if size == 0 || GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).is_err() {
            return (None, None, None);
        }
        let query = |item: &str| -> Option<(*const u8, usize)> {
            let (mut pointer, mut length) = (std::ptr::null_mut(), 0u32);
            VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(item), &mut pointer, &mut length)
                .as_bool()
                .then_some((pointer as *const u8, length as usize))
                .filter(|(p, l)| !p.is_null() && *l > 0)
        };
        let language = query("\\VarFileInfo\\Translation")
            .filter(|(_, l)| *l >= 4)
            .map(|(p, _)| (p.cast::<u16>().read_unaligned(), p.cast::<u16>().add(1).read_unaligned()))
            .unwrap_or((0x0409, 0x04b0));
        let string = |field: &str| {
            let (pointer, length) = query(&format!("\\StringFileInfo\\{:04x}{:04x}\\{field}", language.0, language.1))?;
            let units: Vec<u16> = (0..length).map(|i| pointer.cast::<u16>().add(i).read_unaligned()).take_while(|c| *c != 0).collect();
            let text: String = String::from_utf16_lossy(&units).chars().filter(|c| !c.is_control()).take(120).collect();
            Some(text.trim().to_owned()).filter(|t| !t.is_empty())
        };
        (string("CompanyName"), string("ProductName"), string("FileVersion"))
    }
}

/// The registry class Explorer hands a handler for a place that is not a file.
pub fn place_class(target: &str) -> Option<&'static str> {
    Some(match target {
        "folder" => "Directory",
        "drive" => "Drive",
        "folder-background" => "Directory\\Background",
        "desktop" => "DesktopBackground",
        _ => return None,
    })
}
/// True for the menu of an empty area, where nothing is selected.
pub fn is_background(target: &str) -> bool {
    matches!(target, "folder-background" | "desktop")
}
/// Explorer says that the menu of an empty area has no default entry (`CMF_NODEFAULT`).
pub fn menu_flags(target: &str) -> u32 {
    if is_background(target) { 0x20 } else { 0 }
}

/// Registry classes that apply to a file extension or a place, with a plain name for each.
fn classes(extension: &str) -> Vec<(String, String)> {
    if let Some(own) = place_class(extension) {
        let list: &[(&str, &str)] = match extension {
            "folder" => &[(own, "Folders"), ("Folder", "Folders and drives"), ("AllFilesystemObjects", "All files and folders")],
            "drive" => &[(own, "Drives"), ("Folder", "Folders and drives")],
            "desktop" => &[(own, "Desktop"), ("Directory\\Background", "Empty space in folders")],
            _ => &[(own, "Empty space in folders")],
        };
        return list.iter().map(|(c, l)| ((*c).to_owned(), (*l).to_owned())).collect();
    }
    let mut out = vec![
        ("*".to_owned(), "All files".to_owned()),
        ("AllFilesystemObjects".into(), "All files and folders".into()),
        (format!("SystemFileAssociations\\{extension}"), format!("{extension} files")),
    ];
    let mut add = |class: Option<String>| {
        if let Some(c) = class.filter(|c| !c.contains(['\\', '/'])) {
            out.push((c.clone(), c));
        }
    };
    add(CURRENT_USER
        .open(format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{extension}\\UserChoice"))
        .ok()
        .and_then(|k| text(&k, "ProgId")));
    let key = CLASSES_ROOT.open(extension).ok();
    add(key.as_ref().and_then(|k| text(k, "")));
    if let Some(kind) = key.as_ref().and_then(|k| text(k, "PerceivedType")).filter(|k| !k.contains('\\')) {
        out.push((format!("SystemFileAssociations\\{kind}"), format!("{kind} files")));
    }
    out
}

fn describe(clsid: &str, key_name: &str) -> Handler {
    let class = CLASSES_ROOT.open(format!("CLSID\\{clsid}")).ok();
    let server = class.as_ref().and_then(|c| c.open("InprocServer32").ok()).and_then(|k| text(&k, ""));
    let path = server.as_deref().map(resolve);
    let (company, product, version) = path.as_deref().map(version_info).unwrap_or_default();
    let packaged = CLASSES_ROOT.open(format!("PackagedCom\\ClassIndex\\{clsid}")).is_ok();
    let file_name = path.as_deref().and_then(Path::file_name).map(|f| f.to_string_lossy().into_owned());
    let unsupported = match &path {
        None if packaged => Some("Comes from a packaged app. Daybreak measures classic DLL handlers only."),
        None if class.is_some() => Some("Has no 64-bit in-process DLL."),
        None => Some("Registered for the menu, but its component is missing."),
        Some(p) if !p.exists() => Some("Its DLL is missing."),
        Some(_) if file_name.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("mscoree.dll")) => Some("Needs the .NET runtime, whose start-up would distort the timing."),
        _ => None,
    };
    let readable = guid(key_name).is_none().then(|| key_name.trim().to_owned());
    let name = readable
        .or_else(|| class.as_ref().and_then(|c| text(c, "")))
        .or_else(|| file_name.clone())
        .unwrap_or_else(|| "Unnamed handler".into());
    Handler {
        id: format!("registered:{}", clsid.trim_matches(['{', '}']).to_ascii_lowercase()),
        name: name.chars().filter(|c| !c.is_control()).take(80).collect(),
        controlled: false,
        note: None,
        company,
        product,
        version,
        file_name,
        arch: "x64".into(),
        registered_for: vec![],
        unsupported: unsupported.map(str::to_owned),
        clsid: clsid.to_owned(),
    }
}

/// Controlled handlers first, then registered ones by name.
pub fn list(extension: &str) -> Vec<Handler> {
    let mut found: BTreeMap<String, Handler> = BTreeMap::new();
    for (class, label) in classes(extension) {
        let Ok(root) = CLASSES_ROOT.open(format!("{class}\\shellex\\ContextMenuHandlers")) else { continue };
        let Ok(names) = root.keys() else { continue };
        for name in names {
            let value = root.open(&name).ok().and_then(|k| text(&k, ""));
            let Some(clsid) = value.as_deref().and_then(guid).or_else(|| guid(&name)) else { continue };
            let entry = found.entry(clsid.clone()).or_insert_with(|| describe(&clsid, &name));
            if !entry.registered_for.contains(&label) {
                entry.registered_for.push(label.clone());
            }
        }
    }
    let mut registered: Vec<Handler> = found.into_values().collect();
    registered.sort_by_key(|h| (h.unsupported.is_some(), h.name.to_lowercase()));
    controlled().chain(registered).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_are_strict() {
        assert_eq!(guid("{23170f69-40c1-278a-1000-000100020000}").as_deref(), Some("{23170F69-40C1-278A-1000-000100020000}"));
        for bad in ["", "7-Zip", "{23170f69-40c1-278a-1000-00010002000}", "{23170f69-40c1-278a-1000-0001000200zz}", "..\\..\\x"] {
            assert_eq!(guid(bad), None, "{bad}");
        }
    }

    #[test]
    fn places_use_their_own_registry_classes() {
        let of = |t: &str| classes(t).into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(of("folder"), ["Directory", "Folder", "AllFilesystemObjects"]);
        assert_eq!(of("drive"), ["Drive", "Folder"]);
        assert_eq!(of("folder-background"), ["Directory\\Background"]);
        assert_eq!(of("desktop"), ["DesktopBackground", "Directory\\Background"]);
        assert!(of(".txt").contains(&"*".to_owned()));
    }

    #[test]
    fn listing_is_well_formed_and_hides_paths() {
        for ext in [".txt", ".pdf", ".png", ".zip", "folder", "drive", "folder-background", "desktop"] {
            let all = list(ext);
            assert!(all.iter().take(CONTROLLED.len()).all(|h| h.controlled && h.unsupported.is_none()), "{ext}");
            let json = serde_json::to_string(&all).unwrap();
            assert!(!json.contains(":\\\\"), "a full path leaked for {ext}");
            assert!(!json.to_lowercase().contains("\"clsid\""), "a clsid leaked for {ext}");
        }
    }
}
