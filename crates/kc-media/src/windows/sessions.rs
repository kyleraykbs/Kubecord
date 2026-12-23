//! The programs that have sound open.

use std::collections::HashMap;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
    eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::core::Interface;

/// A running program: its parent and its file name.
#[derive(Clone, Debug)]
pub(crate) struct Process {
    pub parent: u32,
    pub file: String,
}

/// Every running program by its id.
pub(crate) fn processes() -> HashMap<u32, Process> {
    let mut found = HashMap::new();
    // SAFETY: the snapshot is ours until closed, and `entry` knows its size.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let end = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            found.insert(
                entry.th32ProcessID,
                Process {
                    parent: entry.th32ParentProcessID,
                    file: String::from_utf16_lossy(&entry.szExeFile[..end]),
                },
            );
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// The process a program was started as: browsers play sound from a helper
/// process, and capturing works on a process and everything below it.
pub(crate) fn root_of(process: u32, all: &HashMap<u32, Process>) -> u32 {
    let mut root = process;
    // Bounded: a process id can be reused, which could make a circle.
    for _ in 0..32 {
        let Some(this) = all.get(&root) else { break };
        match all.get(&this.parent) {
            Some(parent) if parent.file.eq_ignore_ascii_case(&this.file) && this.parent != root => {
                root = this.parent;
            }
            _ => break,
        }
    }
    root
}

/// The processes with sound open on any output.
pub(crate) fn playing() -> windows::core::Result<Vec<u32>> {
    // COM belongs to a thread; this one is used for nothing else.
    std::thread::spawn(|| {
        // SAFETY: plain COM calls, all between initialising and
        // uninitialising COM on this thread, their objects dropped before.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let found = list();
            CoUninitialize();
            found
        }
    })
    .join()
    .unwrap_or_else(|_| Ok(Vec::new()))
}

/// # Safety
/// COM is initialised on this thread.
unsafe fn list() -> windows::core::Result<Vec<u32>> {
    // SAFETY: as promised by the caller.
    unsafe {
        let mut found = Vec::new();
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for output in 0..outputs.GetCount()? {
            let Ok(manager) = outputs.Item(output).and_then(|device| device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
            else {
                continue;
            };
            let sessions = manager.GetSessionEnumerator()?;
            for session in 0..sessions.GetCount()? {
                let process = sessions
                    .GetSession(session)
                    .and_then(|session| session.cast::<IAudioSessionControl2>())
                    .and_then(|session| session.GetProcessId());
                // 0: the system's own sounds.
                if let Ok(process) = process
                    && process != 0
                    && !found.contains(&process)
                {
                    found.push(process);
                }
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browsers_helper_leads_to_the_browser() {
        let process = |parent, file: &str| Process {
            parent,
            file: file.to_owned(),
        };
        let all = HashMap::from([
            (1, process(0, "explorer.exe")),
            (2, process(1, "firefox.exe")),
            (3, process(2, "Firefox.exe")),
            (9, process(9, "odd.exe")),
        ]);
        assert_eq!(root_of(3, &all), 2);
        assert_eq!(root_of(2, &all), 2);
        assert_eq!(root_of(9, &all), 9);
        assert_eq!(root_of(77, &all), 77);
    }

    #[test]
    fn this_process_is_listed() {
        assert!(processes().contains_key(&std::process::id()));
    }
}
