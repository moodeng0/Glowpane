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
    list().into_iter().filter(|address| numbers(address) == Some((maker, product))).collect()
}

/// The maker and product number in an address. USB has "vid_379a&pid_1806" and Bluetooth has
/// "vid&02379a_pid&1808", where the 02 says who gave out the maker's number.
pub fn numbers(address: &str) -> Option<(u16, u16)> {
    let (before, after) = address.split_once("pid_").or_else(|| address.split_once("pid&"))?;
    let maker = before.trim_end_matches(['&', '_']);
    let number = |text: Option<&str>| u16::from_str_radix(text?, 16).ok();
    Some((number(maker.get(maker.len().checked_sub(4)?..))?, number(after.get(..4))?))
}

/// Everything that's plugged in, as maker and product numbers and what each part is for.
pub fn list_parts() -> Vec<String> {
    let mut parts: Vec<String> = list()
        .iter()
        .filter_map(|address| Line::open_as(address, 0).ok())
        .map(|line| {
            let features: String = line.features.iter().map(|(report, length)| format!(" {report:02X}:{length}")).collect();
            let product = line.product().unwrap_or_default();
            format!("{}  {:04X} {:X}  sizes {:?}{features}  {product}", line.name, line.purpose.0, line.purpose.1, line.sizes)
        })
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

/// The addresses of these products that have a part for `purpose`, in the same order. One we already know isn't
/// opened again, because that can fail for a moment while another app is busy with it.
pub fn choose(products: &[(u16, u16)], purpose: (u16, u16), known: &[&str]) -> Vec<String> {
    let addresses = products.iter().flat_map(|(maker, product)| find(*maker, *product));
    addresses.filter(|address| known.contains(&address.as_str()) || Line::open(address).is_ok_and(|line| line.purpose == purpose)).collect()
}

/// The addresses of parts that `fits` says yes to. It's only asked about ones we don't know yet, and the maker is
/// checked first because that doesn't need opening anything. An empty list of `makers` means any maker.
pub fn search(makers: &[u16], known: &[&str], fits: impl Fn(&str, &Line) -> bool) -> Vec<String> {
    let mut found = list();
    found.retain(|address| {
        (makers.is_empty() || numbers(address).is_some_and(|(maker, _)| makers.contains(&maker)))
            && (known.contains(&address.as_str()) || Line::open_as(address, 0).is_ok_and(|line| fits(address, &line)))
    });
    found
}

/// Asks Windows what something is, without talking to it.
pub fn look_at(address: &str) -> Option<Line> {
    Line::open_as(address, 0).ok()
}

// The maker and product numbers in an address. The rest of it can say too much for a report.
fn name_of(address: &str) -> String {
    numbers(address).map_or("?:?".into(), |(maker, product)| format!("{maker:04x}:{product:04x}"))
}

/// An open line to one part of a device.
pub struct Line {
    device: HANDLE,
    done: HANDLE,
    /// What this part of the device is for: its usage page and usage. One device can have several parts.
    pub purpose: (u16, u16),
    /// How long its messages are: ones it sends, ones it gets, and "feature reports". We never send less than 65.
    sizes: [usize; 3],
    /// The number its longest messages to the device start with, or 0 if they aren't numbered.
    pub report: u8,
    /// The numbers of its "feature reports" and how long each one is, with the number itself.
    pub features: Vec<(u8, usize)>,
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

    /// For parts that only take "feature reports". Windows keeps the pointer part of a mouse to itself, but still
    /// passes those on.
    pub fn open_for_features(address: &str) -> Result<Line> {
        Line::open_as(address, GENERIC_READ.0 | GENERIC_WRITE.0).or_else(|_| {
            let line = Line::open_as(address, 0);
            if let Err(problem) = &line {
                note(format!("{} can't be opened: {}", name_of(address), problem.message()));
            }
            line
        })
    }

    // Without any `access` we can ask Windows what it is, which always works.
    fn open_as(address: &str, access: u32) -> Result<Line> {
        unsafe {
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
            let device = CreateFileW(&HSTRING::from(address), access, share, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None)?;
            let mut line = Line { device, done: HANDLE::default(), purpose: (0, 0), sizes: [65; 3], report: 0, features: vec![], name: name_of(address) };
            line.done = CreateEventW(None, true, false, None)?;
            let mut about = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(device, &mut about) != 0 {
                let mut caps = HIDP_CAPS::default();
                if HidP_GetCaps(about, &mut caps) == HIDP_STATUS_SUCCESS {
                    line.purpose = (caps.UsagePage, caps.Usage);
                    line.sizes = [caps.InputReportByteLength, caps.OutputReportByteLength, caps.FeatureReportByteLength].map(usize::from);
                }
                let mut values = [HIDP_VALUE_CAPS::default(); 8];
                let mut count = values.len() as u16;
                if HidP_GetValueCaps(HidP_Output, values.as_mut_ptr(), &mut count, about) == HIDP_STATUS_SUCCESS {
                    let longest = values[..count as usize].iter().max_by_key(|value| value.BitSize as u32 * value.ReportCount as u32);
                    line.report = longest.map_or(0, |value| value.ReportID);
                }
                // Windows calls some pieces values and others buttons, even if they're just bytes to us.
                let mut count = caps.NumberFeatureValueCaps;
                let mut values = vec![HIDP_VALUE_CAPS::default(); count as usize];
                if count == 0 || HidP_GetValueCaps(HidP_Feature, values.as_mut_ptr(), &mut count, about) != HIDP_STATUS_SUCCESS {
                    values.clear();
                }
                let mut count = caps.NumberFeatureButtonCaps;
                let mut buttons = vec![HIDP_BUTTON_CAPS::default(); count as usize];
                if count == 0 || HidP_GetButtonCaps(HidP_Feature, buttons.as_mut_ptr(), &mut count, about) != HIDP_STATUS_SUCCESS {
                    buttons.clear();
                }
                line.features = lengths(&values, &buttons);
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

    /// The name the maker gave it, such as "Keychron Q1".
    pub fn product(&self) -> Option<String> {
        let mut text = [0u16; 127];
        if unsafe { HidD_GetProductString(self.device, text.as_mut_ptr().cast(), size_of_val(&text) as u32) } == 0 {
            return None;
        }
        let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        let name: String = String::from_utf16_lossy(&text[..end]).chars().filter(|c| !c.is_control()).collect();
        Some(name.trim().to_string()).filter(|name| !name.is_empty())
    }

    /// Sends a "feature report" that starts with its own number.
    pub fn send_numbered(&self, message: &[u8]) -> Result<()> {
        let mut whole = message.to_vec();
        whole.resize(self.sizes[2].max(message.len()), 0);
        let worked = unsafe { HidD_SetFeature(self.device, whole.as_ptr().cast(), whole.len() as u32) } != 0;
        let result = if worked { Ok(()) } else { Err(Error::from_thread()) };
        if let Err(problem) = &result {
            self.note(">", message, Some(problem)); // the ones that work would fill up the notes in a second
        }
        result
    }

    /// Asks for the "feature report" with this number. The answer starts with the number too.
    pub fn fetch_numbered(&self, report: u8, length: usize) -> Result<Vec<u8>> {
        let mut whole = vec![0; self.sizes[2].max(length)];
        whole[0] = report;
        if unsafe { HidD_GetFeature(self.device, whole.as_mut_ptr().cast(), whole.len() as u32) } == 0 {
            let problem = Error::from_thread();
            self.note("<", &[report], Some(&problem));
            return Err(problem);
        }
        whole.truncate(length);
        self.note("<", &whole, None);
        Ok(whole)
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

    /// The first byte is the message's number, or 0 if this device doesn't number them.
    pub fn write(&self, message: &[u8; 65], wait: Duration) -> Result<()> {
        let result = self.send(message, wait);
        self.note(">", &message[1..], result.as_ref().err());
        result
    }

    /// The same, but only writes it down if it goes wrong. Live colors would fill up the notes in a second.
    pub fn write_quietly(&self, message: &[u8; 65], wait: Duration) -> Result<()> {
        let result = self.send(message, wait);
        if let Err(problem) = &result {
            self.note(">", &message[1..], Some(problem));
        }
        result
    }

    fn send(&self, message: &[u8; 65], wait: Duration) -> Result<()> {
        // Windows wants exactly this many bytes, even if the message is shorter.
        let mut whole = message.to_vec();
        whole.resize(if self.sizes[1] == 0 { 65 } else { self.sizes[1] }, 0);
        let result = unsafe {
            let mut job = OVERLAPPED { hEvent: self.done, ..Default::default() };
            let started = WriteFile(self.device, Some(&whole), None, Some(&mut job));
            self.finish(started, &mut job, wait)
        };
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

// How long each numbered message is, from the pieces Windows says are in it.
fn lengths(values: &[HIDP_VALUE_CAPS], buttons: &[HIDP_BUTTON_CAPS]) -> Vec<(u8, usize)> {
    let mut bits: Vec<(u8, usize)> = vec![];
    let mut add = |report: u8, size: usize| match bits.iter_mut().find(|(own, _)| *own == report) {
        Some((_, total)) => *total += size,
        None => bits.push((report, size)),
    };
    for piece in values {
        let usages = unsafe { if piece.IsRange != 0 { (piece.Anonymous.Range.UsageMax - piece.Anonymous.Range.UsageMin) as usize + 1 } else { 1 } };
        add(piece.ReportID, piece.BitSize as usize * usages.max(piece.ReportCount as usize));
    }
    for piece in buttons {
        add(piece.ReportID, 8 * piece.ReportCount as usize); // Windows doesn't say how big they are, but it's nearly always a byte
    }
    bits.into_iter().map(|(report, bits)| (report, bits.div_ceil(8) + 1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_found_in_usb_and_bluetooth_addresses() {
        let cable = r"\\?\hid#vid_379a&pid_1806&mi_02#8&1c3d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let bluetooth = r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02379a_pid&1808_rev&0110_c0ffee123456&col06#a&1&0&0005#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(numbers(cable), Some((0x379A, 0x1806)));
        assert_eq!(numbers(bluetooth), Some((0x379A, 0x1808)));
        assert_eq!(name_of(bluetooth), "379a:1808"); // and not the keyboard's own Bluetooth address
        for odd in ["", "nothing", "pid_", "vid_1&pid_2", "pid&1808"] {
            assert_eq!(numbers(odd), None);
        }
    }
}
