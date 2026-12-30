//! Talks straight to a USB device, for the few that OpenRGB doesn't know.

use std::time::Duration;

use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED};
use windows::Win32::System::Threading::CreateEventW;
use windows::core::{Error, HSTRING, PCWSTR, Result};

use super::notes::note;

/// The addresses of everything plugged in with this maker and product number.
fn find(maker: u16, product: u16) -> Vec<String> {
    let wanted = format!("vid_{maker:04x}&pid_{product:04x}");
    list().into_iter().filter(|address| address.contains(&wanted)).collect()
}

/// Everything that's plugged in, as maker and product numbers and what each part is for.
pub fn list_parts() -> Vec<String> {
    let mut parts: Vec<String> = list()
        .iter()
        .filter_map(|address| Line::open_as(address, 0).ok())
        .map(|line| format!("{}  {:04X} {:X}  sizes {:?}", line.name, line.purpose.0, line.purpose.1, line.sizes))
        .collect();
    parts.sort();
    parts
}

// The addresses of every part of every keyboard, mouse and similar.
fn list() -> Vec<String> {
    let mut found = vec![];
    unsafe {
        let class = HidD_GetHidGuid();
        let Ok(list) = SetupDiGetClassDevsW(Some(&class), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else { return found };
        for number in 0.. {
            let mut item = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(list, None, &class, number, &mut item).is_err() {
                break;
            }
            // The address comes after a small header, in a space that's plenty big enough.
            let mut space = [0u64; 300];
            let detail = space.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(list, &item, Some(detail), size_of_val(&space) as u32, None, None).is_ok() {
                found.push(PCWSTR((&raw const (*detail).DevicePath).cast()).to_string().unwrap_or_default().to_lowercase());
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(list);
    }
    found
}

/// The address of the first of these products that has a part for `purpose`. One we already know isn't opened
/// again, because that can fail for a moment while another app is busy with it.
pub fn choose(products: &[(u16, u16)], purpose: (u16, u16), known: &[&str]) -> Option<String> {
    let mut addresses = products.iter().flat_map(|(maker, product)| find(*maker, *product));
    addresses.find(|address| known.contains(&address.as_str()) || Line::open(address).is_ok_and(|line| line.purpose == purpose))
}

// The maker and product numbers in an address. The rest of it can say too much for a report.
fn name_of(address: &str) -> String {
    let number = |before: &str| address.split(before).nth(1).and_then(|rest| rest.get(..4)).unwrap_or("?");
    format!("{}:{}", number("vid_"), number("pid_"))
}

/// An open line to one part of a device.
pub struct Line {
    device: HANDLE,
    done: HANDLE,
    /// What this part of the device is for: its usage page and usage. One device can have several parts.
    pub purpose: (u16, u16),
    /// How long its messages are: ones it sends, ones it gets, and "feature reports". We never send less than 65.
    sizes: [usize; 3],
    /// Its maker and product number, for the notes.
    name: String,
}

impl Drop for Line {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.device);
            let _ = CloseHandle(self.done);
        }
    }
}

impl Line {
    pub fn open(address: &str) -> Result<Line> {
        let line = Line::open_as(address, GENERIC_READ.0 | GENERIC_WRITE.0);
        if let Err(problem) = &line {
            note(format!("{} can't be opened: {}", name_of(address), problem.message()));
        }
        line
    }

    // Without any `access` we can only ask Windows what it is, which always works.
    fn open_as(address: &str, access: u32) -> Result<Line> {
        unsafe {
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
            let device = CreateFileW(&HSTRING::from(address), access, share, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None)?;
            let mut line = Line { device, done: HANDLE::default(), purpose: (0, 0), sizes: [65; 3], name: name_of(address) };
            line.done = CreateEventW(None, true, false, None)?;
            let mut about = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(device, &mut about) != 0 {
                let mut caps = HIDP_CAPS::default();
                if HidP_GetCaps(about, &mut caps) == HIDP_STATUS_SUCCESS {
                    line.purpose = (caps.UsagePage, caps.Usage);
                    line.sizes = [caps.InputReportByteLength, caps.OutputReportByteLength, caps.FeatureReportByteLength].map(usize::from);
                }
                HidD_FreePreparsedData(about);
            }
            Ok(line)
        }
    }

    // Writes down what was said, without the empty end.
    fn note(&self, arrow: &str, message: &[u8], problem: Option<&Error>) {
        let end = message.iter().rposition(|byte| *byte != 0).map_or(0, |last| last + 1);
        let bytes: Vec<String> = message[..end].iter().map(|byte| format!("{byte:02X}")).collect();
        let problem = problem.map(|problem| format!("  failed: {}", problem.message())).unwrap_or_default();
        note(format!("{} {arrow} {}{problem}", self.name, bytes.join(" ")));
    }

    /// Sends a "feature report", which some devices use for settings.
    pub fn send_feature(&self, message: &[u8; 64]) -> Result<()> {
        let mut whole = vec![0; self.sizes[2].max(65)]; // Windows wants a 0 in front
        whole[1..65].copy_from_slice(message);
        let worked = unsafe { HidD_SetFeature(self.device, whole.as_ptr().cast(), whole.len() as u32) } != 0;
        let result = if worked { Ok(()) } else { Err(Error::from_thread()) };
        self.note(">", message, result.as_ref().err());
        result
    }

    pub fn fetch_feature(&self) -> Result<[u8; 64]> {
        let mut whole = vec![0u8; self.sizes[2].max(65)];
        if unsafe { HidD_GetFeature(self.device, whole.as_mut_ptr().cast(), whole.len() as u32) } == 0 {
            let problem = Error::from_thread();
            self.note("<", &[], Some(&problem));
            return Err(problem);
        }
        let mut message = [0; 64];
        message.copy_from_slice(&whole[1..65]);
        self.note("<", &message, None);
        Ok(message)
    }

    /// The first byte is always 0.
    pub fn write(&self, message: &[u8; 65], wait: Duration) -> Result<()> {
        let mut whole = vec![0; self.sizes[1].max(65)];
        whole[..65].copy_from_slice(message);
        let result = unsafe {
            let mut job = OVERLAPPED { hEvent: self.done, ..Default::default() };
            let started = WriteFile(self.device, Some(&whole), None, Some(&mut job));
            self.finish(started, &mut job, wait)
        };
        self.note(">", &message[1..], result.as_ref().err());
        result.map(|_| ())
    }

    pub fn read(&self, wait: Duration) -> Result<[u8; 65]> {
        let mut whole = vec![0; self.sizes[0].max(65)];
        let result = unsafe {
            let mut job = OVERLAPPED { hEvent: self.done, ..Default::default() };
            let started = ReadFile(self.device, Some(&mut whole), None, Some(&mut job));
            self.finish(started, &mut job, wait)
        };
        let mut message = [0; 65];
        message.copy_from_slice(&whole[..65]);
        self.note("<", &message[1..], result.as_ref().err());
        result.map(|_| message)
    }

    // Waits for Windows to be done with `job`. It must be, before we may let go of its memory.
    unsafe fn finish(&self, started: Result<()>, job: &mut OVERLAPPED, wait: Duration) -> Result<usize> {
        unsafe {
            if let Err(problem) = started
                && problem.code() != ERROR_IO_PENDING.to_hresult()
            {
                return Err(problem);
            }
            let mut count = 0;
            let result = GetOverlappedResultEx(self.device, job, &mut count, wait.as_millis() as u32, false);
            if result.is_err() {
                let _ = CancelIoEx(self.device, Some(job));
                let _ = GetOverlappedResult(self.device, job, &mut count, true);
            }
            result.map(|_| count as usize)
        }
    }
}
