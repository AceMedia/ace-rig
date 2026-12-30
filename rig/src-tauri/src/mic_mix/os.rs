//! The Windows half: the list of devices, and one thread that owns a microphone and an output
//! from opening them to letting them go. Both are shared with other programs (WASAPI's shared
//! mode), so music goes on as it was.

use super::dsp::Shared;
use super::engine::{Device, Fault, Layer, Session, Side};
use super::Mode;
use super::stream::{run, Ends, Format, Pump, Wake, IDLE_MS};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, SetEvent, WaitForMultipleObjects};

const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
const ADAPTER: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822), pid: 2 };
/// Speakers, headphones, a headset and so on, as the driver says.
const SHAPE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e), pid: 0 };
/// "Listen to this device" on a microphone's Listen page. Not in the headers; it is where that
/// page keeps its tick box.
const LISTENS: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x24dbb0fc_9311_4b3d_9cf0_18ff155639d4), pid: 1 };

pub struct Com(bool);

impl Com {
    pub fn new() -> Self {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

type Win<T> = windows::core::Result<T>;

fn all() -> Win<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn property(d: &IMMDevice, key: &PROPERTYKEY) -> Win<PROPVARIANT> {
    unsafe { d.OpenPropertyStore(STGM_READ)?.GetValue(key) }
}

fn text(d: &IMMDevice, key: &PROPERTYKEY) -> String {
    property(d, key).ok().and_then(|v| windows::core::BSTR::try_from(&v).ok()).map(|s| s.to_string()).unwrap_or_default()
}

fn describe(d: &IMMDevice) -> Win<Device> {
    let id = unsafe {
        let p: PWSTR = d.GetId()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    };
    let (name, adapter) = (text(d, &NAME), text(d, &ADAPTER));
    let shape = property(d, &SHAPE).ok().and_then(|v| u32::try_from(&v).ok());
    Ok(Device { id, looks: looks(shape, &name), name, adapter })
}

/// What an output is, as far as can be told. Its name comes first: many a USB headset has a
/// driver that says speakers.
fn looks(shape: Option<u32>, name: &str) -> Option<Mode> {
    let name = name.to_lowercase();
    if ["headphone", "headset", "earphone", "earbud", "buds", "airpods", "hands-free"].iter().any(|w| name.contains(w)) {
        return Some(Mode::Headphones);
    }
    let is = |all: &[EndpointFormFactor]| shape.is_some_and(|s| all.contains(&EndpointFormFactor(s as i32)));
    if is(&[Headphones, Headset, Handset]) {
        Some(Mode::Headphones)
    } else {
        // The last is a television or a screen.
        is(&[Speakers, DigitalAudioDisplayDevice]).then_some(Mode::Speakers)
    }
}

fn flow(side: Side) -> EDataFlow {
    match side {
        Side::Input => eCapture,
        Side::Output => eRender,
    }
}

pub struct Windows;

impl Windows {
    pub fn new() -> Self {
        Windows
    }
}

impl Layer for Windows {
    fn list(&self, side: Side) -> Vec<Device> {
        let _com = Com::new();
        let look = || -> Win<Vec<Device>> {
            unsafe {
                let found = all()?.EnumAudioEndpoints(flow(side), DEVICE_STATE_ACTIVE)?;
                Ok((0..found.GetCount()?).filter_map(|i| found.Item(i).and_then(|d| describe(&d)).ok()).collect())
            }
        };
        look().unwrap_or_default()
    }

    /// The default for ordinary sound, not the one for calls: on a wireless headset that one
    /// turns the music into a telephone line, and using it makes Windows turn other apps down.
    fn usual(&self, side: Side) -> Option<Device> {
        let _com = Com::new();
        let all = all().ok()?;
        let role = if side == Side::Input { eConsole } else { eMultimedia };
        let d = unsafe { all.GetDefaultAudioEndpoint(flow(side), role) }.ok()?;
        describe(&d).ok()
    }

    fn listens(&self, input: &Device) -> bool {
        let _com = Com::new();
        let look = || -> Win<bool> { bool::try_from(&property(&unsafe { all()?.GetDevice(&HSTRING::from(&input.id))? }, &LISTENS)?) };
        look().unwrap_or(false)
    }

    fn open(&self, input: &Device, output: &Device, steady: bool, shared: Arc<Shared>) -> Result<Box<dyn Session>, Fault> {
        let stop = Arc::new(Event::new()?);
        let ended = Arc::new(OnceLock::new());
        let (ready, wait) = mpsc::channel();
        let (done, over) = mpsc::channel::<()>();
        let (input, output, thread_stop, thread_ended) = (input.id.clone(), output.id.clone(), stop.clone(), ended.clone());
        std::thread::Builder::new()
            .name("mic-mix-audio".into())
            .spawn(move || {
                // Told when this thread is over and its devices are free, however it ends.
                let _done = done;
                let _com = Com::new();
                let (mut ends, mut pump, opened) = match Wasapi::open(&input, &output, steady, thread_stop, shared) {
                    Ok(all) => all,
                    Err(fault) => {
                        let _ = ready.send(Err(fault));
                        return;
                    }
                };
                // Nobody waited that long.
                if ready.send(Ok(opened)).is_err() {
                    return;
                }
                // Ahead of everything that does not play sound.
                let task: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
                let mut index = 0;
                let ahead = unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) };
                let fault = run(&mut ends, &mut pump);
                if !ahead.is_null() {
                    unsafe { AvRevertMmThreadCharacteristics(ahead) };
                }
                drop(ends);
                if let Some(fault) = fault {
                    let _ = thread_ended.set(fault);
                }
            })
            .map_err(|e| Fault::Other(format!("The mix could not be started: {e}")))?;
        match wait.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((beyond, words))) => {
                crate::game::log(&crate::data_dir(), &words);
                Ok(Box::new(Running { stop, ended, over: Mutex::new(over), beyond }))
            }
            Ok(Err(fault)) => Err(fault),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                stop.set();
                Err(Fault::Other("The sound devices did not answer.".into()))
            }
            Err(_) => Err(Fault::Other("The mix stopped as it started.".into())),
        }
    }
}

struct Running {
    stop: Arc<Event>,
    ended: Arc<OnceLock<Fault>>,
    over: Mutex<mpsc::Receiver<()>>,
    beyond: f32,
}

impl Session for Running {
    fn ended(&self) -> Option<Fault> {
        // Told after the reason, if there is one. Over without any, the thread has failed.
        let over = matches!(self.over.lock().unwrap_or_else(|e| e.into_inner()).try_recv(), Err(mpsc::TryRecvError::Disconnected));
        self.ended.get().cloned().or_else(|| over.then(|| Fault::Other("The mix stopped because of a fault in Ace Rig.".into())))
    }

    fn beyond(&self) -> f32 {
        self.beyond
    }
}

impl Drop for Running {
    /// The fade and the devices' last buffers take some hundredths of a second. A driver that
    /// hangs is not waited for: its thread lets go when it can.
    fn drop(&mut self) {
        self.stop.set();
        let _ = self.over.lock().unwrap_or_else(|e| e.into_inner()).recv_timeout(Duration::from_millis(1_500));
    }
}

/// An event that resets itself.
struct Event(windows_sys::Win32::Foundation::HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Self, Fault> {
        let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if h.is_null() {
            Err(Fault::Other("Windows had no room to start the mix.".into()))
        } else {
            Ok(Event(h))
        }
    }

    fn set(&self) {
        unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn fault(e: windows::core::Error, side: Side) -> Fault {
    match e.code() {
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED | AUDCLNT_E_SERVICE_NOT_RUNNING | AUDCLNT_E_ENDPOINT_CREATE_FAILED => Fault::Lost,
        // There a moment ago and gone when it was asked for.
        c if c.0 as u32 == 0x8007_0490 => Fault::Lost,
        AUDCLNT_E_DEVICE_IN_USE | AUDCLNT_E_EXCLUSIVE_MODE_ONLY => Fault::Busy(side),
        E_ACCESSDENIED if side == Side::Input => Fault::Denied,
        c => {
            let what = if side == Side::Input { "microphone" } else { "output" };
            let words = e.message();
            Fault::Other(format!("Windows could not use the {what}: {} (0x{:08X})", if words.is_empty() { "it gave no reason" } else { words.trim_end_matches('.') }, c.0))
        }
    }
}

/// One of the two devices, set up and not started.
struct Opened {
    client: IAudioClient,
    format: Format,
    period: u32,
    buffer: u32,
    /// Why the shortest turns could not be had.
    long: Option<i32>,
}

impl Opened {
    fn new(id: &str, side: Side, event: &Event) -> Result<Self, Fault> {
        let bad = |e| fault(e, side);
        unsafe {
            let d = all().and_then(|a| a.GetDevice(&HSTRING::from(id))).map_err(bad)?;
            let mut client: IAudioClient = d.Activate(CLSCTX_ALL, None).map_err(bad)?;
            let wave = Wave(client.GetMixFormat().map_err(bad)?);
            let format = wave.format().ok_or_else(|| Fault::Other(format!("The {} uses a sound format Ace Rig does not know.", if side == Side::Input { "microphone" } else { "output" })))?;
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_NOPERSIST;
            // The shortest turns the driver offers, where it offers a choice. It refuses while
            // another program holds the device to other ones.
            let short = client.cast::<IAudioClient3>().and_then(|c| {
                let (mut usual, mut unit, mut least, mut most) = (0, 0, 0, 0);
                c.GetSharedModeEnginePeriod(wave.0, &mut usual, &mut unit, &mut least, &mut most)?;
                // This call takes no other flag.
                c.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, least, wave.0, None)?;
                Ok(least)
            });
            let long = short.as_ref().err().map(|e| e.code().0);
            let period = match short {
                Ok(p) if p > 0 => p,
                _ => {
                    // One that failed halfway cannot be used again.
                    client = d.Activate(CLSCTX_ALL, None).map_err(bad)?;
                    let mut usual = 0;
                    client.GetDevicePeriod(Some(&mut usual), None).map_err(bad)?;
                    client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, wave.0, None).map_err(bad)?;
                    ((usual as f64 * format.rate as f64 / 1e7).round() as u32).max(1)
                }
            };
            client.SetEventHandle(HANDLE(event.0)).map_err(bad)?;
            let buffer = client.GetBufferSize().map_err(bad)?;
            Ok(Opened { client, format, period, buffer, long })
        }
    }

    /// For the log.
    fn words(&self) -> String {
        let why = self.long.map(|c| format!(", the usual ones (0x{c:08X})")).unwrap_or_default();
        format!("{:?} at {} Hz, {} channels, turns of {:.1} ms{why}", self.format.kind, self.format.rate, self.format.channels, self.secs() * 1000.0)
    }

    fn secs(&self) -> f64 {
        self.period as f64 / self.format.rate as f64
    }
}

/// A format as Windows gave it, to be given back.
struct Wave(*mut WAVEFORMATEX);

impl Wave {
    fn format(&self) -> Option<Format> {
        if self.0.is_null() {
            return None;
        }
        unsafe {
            let more = std::ptr::read_unaligned(std::ptr::addr_of!((*self.0).cbSize)) as usize;
            Format::parse(std::slice::from_raw_parts(self.0 as *const u8, std::mem::size_of::<WAVEFORMATEX>() + more))
        }
    }
}

impl Drop for Wave {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as _)) };
    }
}

struct Wasapi {
    // In this order, so that everything of the devices goes before the events they signal.
    capture: IAudioCaptureClient,
    render: IAudioRenderClient,
    mic: Opened,
    phones: Opened,
    /// Frames kept waiting at the output.
    queue: u32,
    began: Instant,
    heard: Event,
    wanted: Event,
    stop: Arc<Event>,
}

/// How much waits at the output, in frames. One turn is enough where a turn is long; short ones
/// leave no time to be late, so there it is two. `steady` adds one more.
fn queue(period: u32, rate: u32, buffer: u32, steady: bool) -> u32 {
    let turns = if period as f64 / (rate as f64) < 0.005 { 2 } else { 1 } + steady as u32;
    (period * turns).min(buffer)
}

/// What is kept in hand between the devices, in seconds.
fn spare(chunk: f64, steady: bool) -> f64 {
    (chunk / 4.0).max(0.001) + if steady { 0.008 } else { 0.0 }
}

impl Wasapi {
    fn open(input: &str, output: &str, steady: bool, stop: Arc<Event>, shared: Arc<Shared>) -> Result<(Self, Pump, (f32, String)), Fault> {
        let (heard, wanted) = (Event::new()?, Event::new()?);
        let mic = Opened::new(input, Side::Input, &heard)?;
        let phones = Opened::new(output, Side::Output, &wanted)?;
        let capture = unsafe { mic.client.GetService::<IAudioCaptureClient>() }.map_err(|e| fault(e, Side::Input))?;
        let render = unsafe { phones.client.GetService::<IAudioRenderClient>() }.map_err(|e| fault(e, Side::Output))?;
        let queue = queue(phones.period, phones.format.rate, phones.buffer, steady);
        let mut pump = Pump::new(mic.format, phones.format, mic.secs(), spare(mic.secs(), steady), phones.buffer.max(mic.buffer) as usize, queue as usize, shared);
        // What waits at the output, and the turn Windows itself takes to mix it.
        let beyond = queue as f64 / phones.format.rate as f64 + phones.secs();
        let mut w = Wasapi { capture, render, mic, phones, queue, began: Instant::now(), heard, wanted, stop };
        // Silence to start with, so that the output has something to play from the first turn.
        w.play(&mut pump)?;
        unsafe {
            w.mic.client.Start().map_err(|e| fault(e, Side::Input))?;
            w.phones.client.Start().map_err(|e| fault(e, Side::Output))?;
        }
        let words = format!("mic mix: microphone {}; output {}", w.mic.words(), w.phones.words());
        Ok((w, pump, (beyond as f32, words)))
    }

}

impl Drop for Wasapi {
    fn drop(&mut self) {
        unsafe {
            let _ = self.phones.client.Stop();
            let _ = self.mic.client.Stop();
        }
    }
}

impl Ends for Wasapi {
    type Fault = Fault;

    fn wait(&mut self) -> Wake {
        let on = [self.stop.0, self.wanted.0, self.heard.0];
        match unsafe { WaitForMultipleObjects(3, on.as_ptr(), 0, IDLE_MS) } {
            WAIT_OBJECT_0 => Wake::Stop,
            WAIT_TIMEOUT => Wake::Idle,
            n if n <= WAIT_OBJECT_0 + 2 => Wake::Sound,
            // It cannot wait any more, so it must not go round and round.
            _ => {
                std::thread::sleep(Duration::from_millis(IDLE_MS as u64));
                Wake::Idle
            }
        }
    }

    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64()
    }

    fn capture(&mut self, pump: &mut Pump) -> Result<bool, Fault> {
        let (size, mut any) = (self.mic.format.frame(), false);
        // A device that never runs out must not keep the output waiting.
        for _ in 0..32 {
            unsafe {
                let bad = |e| fault(e, Side::Input);
                if self.capture.GetNextPacketSize().map_err(bad)? == 0 {
                    break;
                }
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None).map_err(bad)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                let heard = (!silent).then(|| std::slice::from_raw_parts(data, frames as usize * size));
                pump.captured(heard, frames as usize, self.now());
                self.capture.ReleaseBuffer(frames).map_err(bad)?;
                any = true;
            }
        }
        Ok(any)
    }

    fn play(&mut self, pump: &mut Pump) -> Result<bool, Fault> {
        unsafe {
            let bad = |e| fault(e, Side::Output);
            let room = self.queue.saturating_sub(self.phones.client.GetCurrentPadding().map_err(bad)?);
            if room > 0 {
                let data = self.render.GetBuffer(room).map_err(bad)?;
                pump.play(std::slice::from_raw_parts_mut(data, room as usize * self.phones.format.frame()), self.now());
                self.render.ReleaseBuffer(room, 0).map_err(bad)?;
            }
            Ok(room > 0)
        }
    }

    fn silent(&self) -> Fault {
        Fault::Lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_at_the_output_follows_its_turns() {
        assert_eq!(queue(128, 48_000, 1024, false), 256);
        assert_eq!(queue(480, 48_000, 1056, false), 480);
        assert_eq!(queue(480, 48_000, 1056, true), 960);
        assert_eq!(queue(441, 44_100, 500, true), 500, "never more than there is");
        assert_eq!((spare(0.01, false), spare(128.0 / 48_000.0, false)), (0.0025, 0.001));
    }

    #[test]
    fn an_output_is_told_by_its_name_and_then_by_its_driver() {
        assert_eq!(looks(Some(1), "Speakers (Realtek Audio)"), Some(Mode::Speakers));
        assert_eq!(looks(Some(1), "Headset Earphone (USB)"), Some(Mode::Headphones));
        assert_eq!(looks(Some(3), "Realtek HD Audio 2nd output"), Some(Mode::Headphones));
        assert_eq!(looks(Some(9), "LG TV"), Some(Mode::Speakers));
        assert_eq!((looks(Some(10), "Thing"), looks(None, "Thing")), (None, None));
    }

    #[test]
    fn what_windows_says_becomes_a_reason() {
        let e = |code| fault(windows::core::Error::from_hresult(code), Side::Input);
        assert_eq!(e(AUDCLNT_E_DEVICE_INVALIDATED), Fault::Lost);
        assert_eq!(e(AUDCLNT_E_DEVICE_IN_USE), Fault::Busy(Side::Input));
        assert_eq!(e(E_ACCESSDENIED), Fault::Denied);
        assert!(matches!(e(AUDCLNT_E_UNSUPPORTED_FORMAT), Fault::Other(w) if w.contains("microphone") && w.contains("0x88890008")));
    }

    /// By hand: `cargo test --lib mic_mix -- --ignored --nocapture`. Reads the list of devices
    /// and the "Listen" tick. It opens none of them and changes nothing.
    #[test]
    #[ignore]
    fn shows_the_devices_here() {
        for side in [Side::Input, Side::Output] {
            println!("{side:?}, by default {:?}", Windows.usual(side).map(|d| d.name));
            for d in Windows.list(side) {
                println!("  {} on {}{}", d.name, d.adapter, if Windows.listens(&d) { ", listened to by Windows" } else { "" });
            }
        }
    }
}
