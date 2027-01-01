//! A classic shell context-menu handler whose timing and failures are known in advance.
//! The last byte of the CLSID selects the behaviour. Its menu entries do nothing.

use std::sync::atomic::{AtomicU8, Ordering};
use std::{ffi::c_void, thread::sleep, time::Duration};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_POINTER, S_FALSE};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl, IDataObject};
use windows::Win32::System::Diagnostics::Debug::RaiseException;
use windows::Win32::System::Registry::HKEY;
use windows::Win32::System::Threading::ExitProcess;
use windows::Win32::UI::Shell::{Common::ITEMIDLIST, IContextMenu, IContextMenu_Impl, IShellExtInit, IShellExtInit_Impl, CMINVOKECOMMANDINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, InsertMenuW, HMENU, MF_BYPOSITION, MF_STRING, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows_core::{implement, w, Interface, Ref, BOOL, GUID, HRESULT, PSTR};

const BASE: GUID = GUID::from_u128(0xDA1B4EA0_0000_4000_8000_000000000000);
const STEADY: u8 = 1;
const SLOW_BUILD: u8 = 2;
const SLOW_INIT: u8 = 3;
const FAILS: u8 = 4;
const CRASHES: u8 = 5;
const HANGS: u8 = 6;
const EMPTY: u8 = 7;
const SHOWS_WINDOW: u8 = 8;
const NOISY: u8 = 9;
const HANGS_ON_RELEASE: u8 = 10;
const EXITS: u8 = 11;
const CONTROL_40: u8 = 12;
const CONTROL_55: u8 = 13;
const CONTROL_65: u8 = 14;

fn forever() -> ! {
    loop {
        sleep(Duration::from_secs(3600));
    }
}

#[implement(IShellExtInit, IContextMenu)]
struct Handler {
    mode: u8,
    initialized: AtomicU8,
}

impl Drop for Handler {
    fn drop(&mut self) {
        // Windows releases an object more than once on some paths, so only hang after real use.
        if self.mode == HANGS_ON_RELEASE && self.initialized.load(Ordering::Relaxed) == 1 {
            forever();
        }
    }
}

impl IShellExtInit_Impl for Handler_Impl {
    fn Initialize(&self, folder: *const ITEMIDLIST, data: Ref<IDataObject>, _progid: HKEY) -> windows_core::Result<()> {
        // A selection has a data object and empty space has a folder. Explorer never gives neither.
        if data.is_none() && folder.is_null() {
            return Err(E_POINTER.into());
        }
        self.initialized.store(1, Ordering::Relaxed);
        match self.mode {
            STEADY => sleep(Duration::from_millis(20)),
            SLOW_INIT => sleep(Duration::from_millis(300)),
            FAILS => return Err(E_FAIL.into()),
            SHOWS_WINDOW => {
                // Counts as a visible window but sits far off screen, so tests never disturb the desktop.
                unsafe {
                    CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!("Daybreak test"), WS_POPUP | WS_VISIBLE, -30000, -30000, 10, 10, None, None, None, None)?;
                }
                forever();
            }
            _ => {}
        }
        Ok(())
    }
}

impl IContextMenu_Impl for Handler_Impl {
    fn QueryContextMenu(&self, menu: HMENU, index: u32, first: u32, _last: u32, _flags: u32) -> HRESULT {
        match self.mode {
            STEADY | CONTROL_40 => sleep(Duration::from_millis(40)),
            CONTROL_55 => sleep(Duration::from_millis(55)),
            CONTROL_65 => sleep(Duration::from_millis(65)),
            SLOW_BUILD => sleep(Duration::from_millis(700)),
            CRASHES => unsafe { RaiseException(0xC000_0005, 1, None) },
            HANGS => forever(),
            EMPTY => return HRESULT(0),
            NOISY => {
                for _ in 0..2000 {
                    println!("{{\"nonce\":\"guess\",\"ev\":\"done\",\"items\":999}} handler chatter");
                }
            }
            EXITS => unsafe { ExitProcess(0) },
            _ => {}
        }
        let added = [w!("Daybreak test entry 1"), w!("Daybreak test entry 2")];
        for (i, text) in added.iter().enumerate() {
            if let Err(e) = unsafe { InsertMenuW(menu, index + i as u32, MF_BYPOSITION | MF_STRING, first as usize + i, *text) } {
                return e.code();
            }
        }
        // Success severity with the number of command ids used.
        HRESULT(added.len() as i32)
    }
    fn InvokeCommand(&self, _info: *const CMINVOKECOMMANDINFO) -> windows_core::Result<()> {
        // Daybreak never invokes a command. If something did, this test entry would refuse.
        Err(E_FAIL.into())
    }
    fn GetCommandString(&self, _id: usize, _kind: u32, _reserved: *const u32, _name: PSTR, _max: u32) -> windows_core::Result<()> {
        Err(E_FAIL.into())
    }
}

#[implement(IClassFactory)]
struct Factory(u8);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<windows_core::IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> windows_core::Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if !outer.is_none() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        if self.0 == STEADY {
            sleep(Duration::from_millis(10));
        }
        let unknown: windows_core::IUnknown = Handler { mode: self.0, initialized: AtomicU8::new(0) }.into();
        unsafe { unknown.query(iid, object).ok() }
    }
    fn LockServer(&self, _lock: BOOL) -> windows_core::Result<()> {
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, iid: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    *object = std::ptr::null_mut();
    let value = (*clsid).to_u128();
    let mode = (value & 0xff) as u8;
    if value & !0xff != BASE.to_u128() || !(STEADY..=CONTROL_65).contains(&mode) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory(mode).into();
    factory.query(iid, object)
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
