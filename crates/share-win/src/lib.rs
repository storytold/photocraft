//! Opens the Windows share window with one file.
//!
//! This is its own crate because the rest of PhotoCraft forbids `unsafe` code, and the COM calls
//! below need it. The other crates only call `share_file`.

/// Opens the Windows share window offering the file at `path` (an absolute path).
#[cfg(windows)]
pub fn share_file(path: &str) -> Result<(), String> {
    imp::share_file(path).map_err(|e| e.to_string())
}

/// Share is only built for Windows.
#[cfg(not(windows))]
pub fn share_file(_path: &str) -> Result<(), String> {
    Err("Share is only available on Windows".into())
}

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::IDataTransferManagerInterop;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::{AgileReference, HSTRING, Interface, Ref, Result};
    use windows_collections::IIterable;

    /// The file the share window offers (title and item), set just before it opens.
    static PENDING: Mutex<Option<(String, AgileReference<IStorageItem>)>> = Mutex::new(None);
    /// The window the data handler is registered for (0 = none yet), so it is added only once.
    static REGISTERED: AtomicIsize = AtomicIsize::new(0);

    pub fn share_file(path: &str) -> Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let hwnd = GetForegroundWindow();
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
            let title = file.Name()?.to_string();
            let item: IStorageItem = file.cast()?;
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((title, AgileReference::new(&item)?));

            let interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
            let window = hwnd.0 as isize;
            if REGISTERED.load(Ordering::Relaxed) != window {
                let manager: DataTransferManager = interop.GetForWindow(hwnd)?;
                manager.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(
                    |_, args: Ref<'_, DataRequestedEventArgs>| -> Result<()> { fill(args.as_ref()) },
                ))?;
                REGISTERED.store(window, Ordering::Relaxed);
            }
            interop.ShowShareUIForWindow(hwnd)
        }
    }

    /// Windows asks for the data: hand it the pending file.
    fn fill(args: Option<&DataRequestedEventArgs>) -> Result<()> {
        let Some(args) = args else { return Ok(()) };
        let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        let Some((title, item)) = pending.as_ref() else { return Ok(()) };
        let item = item.resolve()?;
        let data = args.Request()?.Data()?;
        data.Properties()?.SetTitle(&HSTRING::from(title.as_str()))?;
        data.SetStorageItems(&IIterable::<IStorageItem>::from(vec![Some(item)]), true)?;
        Ok(())
    }
}