//! One process, one handler, one measurement. Started and stopped only by the watchdog.
#![cfg_attr(not(test), windows_subsystem = "console")]

use menu_worker::discovery::{is_background, place_class};
use menu_worker::protocol::{Event, Message, Phase, Request};
use std::fs::File;
use std::io::{BufRead, Write};
use std::os::windows::io::FromRawHandle;
use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::ApplicationInstallationAndServicing::{ActivateActCtx, CreateActCtxW, ACTCTXW};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IBindCtx, IDataObject, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::System::Console::{GetStdHandle, SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX};
use windows::Win32::System::LibraryLoader::SetDllDirectoryW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Registry::{RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Shell::{
    AssocQueryKeyW, BHID_DataObject, Common::ITEMIDLIST, FOLDERID_Desktop, IContextMenu, IShellExtInit, IShellItem, SHCreateItemFromParsingName, SHGetIDListFromObject,
    SHGetKnownFolderIDList, ASSOCF_INIT_DEFAULTTOSTAR, ASSOCKEY_CLASS,
};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount};
use windows_core::{w, Interface, GUID, HSTRING, PCWSTR};

struct Channel {
    pipe: File,
    nonce: String,
}
impl Channel {
    fn send(&mut self, event: Event) {
        let mut line = serde_json::to_vec(&Message { nonce: self.nonce.clone(), event }).unwrap_or_default();
        line.push(b'\n');
        if self.pipe.write_all(&line).and_then(|_| self.pipe.flush()).is_err() {
            std::process::exit(3); // the watchdog is gone
        }
    }
}

/// Keeps the result pipe private and points the normal output handles at NUL, so nothing a handler prints
/// can reach the watchdog.
fn private_pipe() -> windows_core::Result<File> {
    unsafe {
        let me = GetCurrentProcess();
        let mut copy = HANDLE::default();
        DuplicateHandle(me, GetStdHandle(STD_OUTPUT_HANDLE)?, me, &mut copy, 0, false, DUPLICATE_SAME_ACCESS)?;
        let nul = File::options().write(true).open("NUL").map_err(windows_core::Error::from)?;
        let raw = HANDLE(std::os::windows::io::IntoRawHandle::into_raw_handle(nul));
        SetStdHandle(STD_OUTPUT_HANDLE, raw)?;
        SetStdHandle(STD_ERROR_HANDLE, raw)?;
        Ok(File::from_raw_handle(copy.0))
    }
}

fn ticks() -> i64 {
    let mut t = 0;
    unsafe { QueryPerformanceCounter(&mut t).ok() };
    t
}

/// The begin message is sent before the clock starts, so reporting never counts as handler time.
fn timed<T>(channel: &mut Channel, phase: Phase, work: impl FnOnce() -> windows_core::Result<T>) -> Result<T, ()> {
    let mut frequency = 1;
    unsafe { QueryPerformanceFrequency(&mut frequency).ok() };
    channel.send(Event::Begin { phase });
    let start = ticks();
    let result = work();
    let us = (ticks() - start) as f64 * 1e6 / frequency as f64;
    match result {
        Ok(value) => {
            channel.send(Event::End { phase, us });
            Ok(value)
        }
        Err(e) => {
            channel.send(Event::Failed { phase, hresult: e.code().0 });
            Err(())
        }
    }
}

/// What a handler is told about the place that was right-clicked. Either a selection or, for empty space, the folder behind it.
struct Target {
    folder: Option<*const ITEMIDLIST>, // freed with the process
    data: Option<IDataObject>,
    key: Option<HKEY>,
}

fn setup(request: &Request) -> windows_core::Result<(GUID, Target)> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        if request.controlled {
            let exe = std::env::current_exe().map_err(windows_core::Error::from)?;
            let dir = exe.parent().unwrap_or(&exe).to_path_buf();
            let manifest = HSTRING::from(dir.join("daybreak_test_handler.manifest").as_os_str());
            let context = ACTCTXW { cbSize: std::mem::size_of::<ACTCTXW>() as u32, lpSource: PCWSTR(manifest.as_ptr()), ..Default::default() };
            let handle = CreateActCtxW(&context)?;
            debug_assert!(handle != INVALID_HANDLE_VALUE);
            let mut cookie = 0;
            ActivateActCtx(Some(handle), &mut cookie)?;
        }
        let clsid = GUID::try_from(request.clsid.trim_matches(['{', '}']))?;
        // Explorer passes the class key. Some handlers accept none, so a missing key is not fatal.
        let key = match place_class(&request.extension) {
            Some(class) => {
                let mut key = HKEY::default();
                RegOpenKeyExW(HKEY_CLASSES_ROOT, &HSTRING::from(class), None, KEY_READ, &mut key).ok().ok().map(|_| key)
            }
            None => AssocQueryKeyW(ASSOCF_INIT_DEFAULTTOSTAR, ASSOCKEY_CLASS, &HSTRING::from(&request.extension), PCWSTR::null()).ok(),
        };
        if request.extension == "desktop" {
            let folder = SHGetKnownFolderIDList(&FOLDERID_Desktop, 0, None)?;
            return Ok((clsid, Target { folder: Some(folder), data: None, key }));
        }
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(&request.file), None::<&IBindCtx>)?;
        if is_background(&request.extension) {
            return Ok((clsid, Target { folder: Some(SHGetIDListFromObject(&item)?), data: None, key }));
        }
        let data: IDataObject = item.BindToHandler(None::<&IBindCtx>, &BHID_DataObject)?;
        Ok((clsid, Target { folder: None, data: Some(data), key }))
    }
}

fn measure(channel: &mut Channel, request: &Request) -> Result<(), ()> {
    let (clsid, target) = timed(channel, Phase::Setup, || setup(request))?;
    let init: IShellExtInit = timed(channel, Phase::Activation, || unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) })?;
    timed(channel, Phase::Initialization, || unsafe { init.Initialize(target.folder, target.data.as_ref(), target.key) })?;
    let (menu, built) = unsafe {
        let menu = CreatePopupMenu().map_err(|e| channel.send(Event::Failed { phase: Phase::MenuConstruction, hresult: e.code().0 }))?;
        let built = timed(channel, Phase::MenuConstruction, || {
            let context: IContextMenu = init.cast()?;
            // Entries are only counted. Their text is not read, and no command is ever invoked.
            context.QueryContextMenu(menu, 0, 1, 0x7fff, request.flags).ok()
        });
        (menu, built)
    };
    built?;
    let items = unsafe { GetMenuItemCount(Some(menu)) }.max(0) as u32;
    channel.send(Event::Done { items });
    channel.send(Event::Begin { phase: Phase::Release });
    unsafe { let _ = DestroyMenu(menu); }
    drop(init);
    channel.send(Event::Released);
    Ok(())
}

fn main() {
    let mut line = String::new();
    // The watchdog puts this process in its job before it sends the request, so nothing runs uncontained.
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        std::process::exit(2);
    }
    let Ok(request) = serde_json::from_str::<Request>(&line) else {
        eprintln!("daybreak-worker is started by Daybreak and does nothing on its own.");
        std::process::exit(2);
    };
    let Ok(pipe) = private_pipe() else { std::process::exit(2) };
    let mut channel = Channel { pipe, nonce: request.nonce.clone() };
    if menu_worker::system::is_elevated() {
        channel.send(Event::Refused);
        std::process::exit(4);
    }
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        let _ = SetDllDirectoryW(w!("")); // no DLLs from the current directory
    }
    let code = if measure(&mut channel, &request).is_ok() { 0 } else { 1 };
    // Skip DLL unload code: the measurement is over and the process is disposable.
    std::process::exit(code);
}
