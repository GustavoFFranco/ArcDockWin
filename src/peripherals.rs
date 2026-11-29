//! Indicadores de periféricos Bluetooth. A consulta ao Windows e ao GATT roda fora da UI.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::Devices::Bluetooth::GenericAttributeProfile::{GattCommunicationStatus, GattDeviceService};
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Storage::Streams::DataReader;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CM_LOCATE_DEVNODE_NORMAL, CM_Get_DevNode_PropertyW,
    CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{DEVPROP_TYPE_BYTE, DEVPROPTYPE};
use windows::Win32::Foundation::{DEVPROPKEY, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{GUID, PCWSTR, w};

use crate::bluetooth::{self, G_HEADPHONE, G_KEYBOARD, G_MOUSE, uuid16};
use crate::config;
use crate::i18n::tr;
use crate::panel::{Event, PanelContent, Widget};

pub const WM_PERIPHERALS: u32 = WM_APP + 32;
pub const REFRESH_MS: u32 = 15_000;
pub const PANEL_KEY: &str = "peripheral";
const BATTERY_SERVICE: GUID = uuid16(0x180F);
const BATTERY_LEVEL: GUID = uuid16(0x2A19);
const BATTERY_LEVEL_STATUS: GUID = uuid16(0x2BED);
// Propriedade usada pela pilha Bluetooth do Windows (inclusive HFP, para fones clássicos).
const WINDOWS_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
    pid: 2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Mouse,
    Headphones,
    Keyboard,
    Generic,
}

impl Icon {
    pub const ALL: [Self; 4] = [Self::Mouse, Self::Headphones, Self::Keyboard, Self::Generic];

    fn from_glyph(glyph: u16) -> Self {
        match glyph {
            G_MOUSE => Self::Mouse,
            G_HEADPHONE => Self::Headphones,
            G_KEYBOARD => Self::Keyboard,
            _ => Self::Generic,
        }
    }

    pub fn module_key(self) -> &'static str {
        match self {
            Self::Mouse => "peripheral_mouse",
            Self::Headphones => "peripheral_headphones",
            Self::Keyboard => "peripheral_keyboard",
            Self::Generic => "peripheral_generic",
        }
    }

    pub fn module_label(self) -> &'static str {
        match self {
            Self::Mouse => "Mouse Bluetooth",
            Self::Headphones => "Fones Bluetooth",
            Self::Keyboard => "Teclado Bluetooth",
            Self::Generic => "Outros dispositivos Bluetooth",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mouse => "Mouse",
            Self::Headphones => "Fones de ouvido",
            Self::Keyboard => "Teclado",
            Self::Generic => "Dispositivo genérico",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub address: u64,
    pub category: Icon,
    name: String,
    classic: bool,
    le: bool,
    pub percent: Option<u8>,
    pub charging: Option<bool>,
}

static BUSY: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicUsize = AtomicUsize::new(0);
static PENDING: Mutex<Option<(usize, Vec<Device>)>> = Mutex::new(None);
static DEVICES: Mutex<Vec<Device>> = Mutex::new(Vec::new());

pub fn devices() -> Vec<Device> {
    DEVICES.lock().map(|devices| devices.clone()).unwrap_or_default()
}

pub fn reset() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut devices) = DEVICES.lock() {
        devices.clear();
    }
}

pub fn refresh(hwnd: HWND) {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let hwnd = hwnd.0 as isize;
    let generation = GENERATION.load(Ordering::Relaxed);
    let worker = std::thread::Builder::new().name("peripheral-battery".into()).spawn(move || {
        bluetooth::mta();
        let devices = load_connected();
        if let Ok(mut pending) = PENDING.lock() {
            *pending = Some((generation, devices));
        }
        BUSY.store(false, Ordering::Release);
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_PERIPHERALS, WPARAM(0), LPARAM(0));
        }
    });
    if worker.is_err() {
        BUSY.store(false, Ordering::Release);
    }
}

/// Só a janela principal troca o retrato lido pelas barras e pelos painéis.
pub fn apply_refresh() -> bool {
    let Ok(mut pending) = PENDING.lock() else { return false };
    let Some((generation, next)) = pending.take() else { return false };
    let Ok(mut current) = DEVICES.lock() else { return false };
    if generation != GENERATION.load(Ordering::Relaxed) || *current == next {
        return false;
    }
    *current = next;
    true
}

fn load_connected() -> Vec<Device> {
    let connected = BluetoothConnectionStatus::Connected;
    let mut devices = BTreeMap::new();
    for info in bluetooth::find_all(BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)) {
        let Ok(id) = info.Id() else { continue };
        let Ok(d) = BluetoothDevice::FromIdAsync(&id).and_then(|op| op.join()) else { continue };
        let Ok(address) = d.BluetoothAddress() else { continue };
        if address == 0 || d.ConnectionStatus() != Ok(connected) {
            continue;
        }
        let name = d.Name().or_else(|_| info.Name()).map(|n| n.to_string()).unwrap_or_default();
        let (glyph, _) = bluetooth::classic_glyph(d.ClassOfDevice().and_then(|c| c.RawValue()).unwrap_or(0));
        devices.insert(address, Device {
            address, category: Icon::from_glyph(glyph), name, classic: true, le: false, percent: None, charging: None,
        });
    }
    let mut le_devices = Vec::new();
    for info in bluetooth::find_all(BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)) {
        let Ok(id) = info.Id() else { continue };
        let Ok(d) = BluetoothLEDevice::FromIdAsync(&id).and_then(|op| op.join()) else { continue };
        let Ok(address) = d.BluetoothAddress() else { continue };
        if address == 0 || d.ConnectionStatus() != Ok(connected) {
            continue;
        }
        let category = Icon::from_glyph(bluetooth::le_glyph(d.Appearance().and_then(|a| a.RawValue()).unwrap_or(0)));
        let name = d.Name().or_else(|_| info.Name()).map(|n| n.to_string()).unwrap_or_default();
        let device = devices.entry(address).or_insert_with(|| Device {
            address, category, name: name.clone(), classic: false, le: true, percent: None, charging: None,
        });
        device.le = true;
        if device.name.is_empty() {
            device.name = name;
        }
        if device.category == Icon::Generic {
            device.category = category;
        }
        le_devices.push((address, d));
    }
    if devices.is_empty() {
        return Vec::new();
    }

    for enumerator in [w!("BTHENUM"), w!("BTHLE")] {
        for (address, percent) in pnp_levels(enumerator) {
            if let Some(device) = devices.get_mut(&address) {
                device.percent.get_or_insert(percent);
            }
        }
    }
    for (address, d) in le_devices {
        if let Some(device) = devices.get_mut(&address) {
            let (percent, charging) = le_battery(&d, device.percent.is_none());
            device.percent = device.percent.or(percent);
            device.charging = charging;
        }
    }
    devices.into_values().collect()
}

/// Associa os nós Bluetooth aos dispositivos pelo endereço no ID (nomes podem se repetir).
fn pnp_levels(enumerator: PCWSTR) -> Vec<(u64, u8)> {
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    unsafe {
        let mut len = 0;
        if CM_Get_Device_ID_List_SizeW(&mut len, enumerator, flags) != CR_SUCCESS {
            return Vec::new();
        }
        let mut ids = vec![0; len as usize];
        if CM_Get_Device_ID_ListW(enumerator, &mut ids, flags) != CR_SUCCESS {
            return Vec::new();
        }
        let mut levels = Vec::new();
        let mut start = 0;
        for end in ids.iter().enumerate().filter_map(|(i, &c)| (c == 0).then_some(i)) {
            if start == end {
                break;
            }
            let node_id = String::from_utf16_lossy(&ids[start..end]).to_ascii_uppercase();
            let id = PCWSTR(ids[start..].as_ptr());
            start = end + 1;
            let Some(address) = node_id.split('\\').nth(1)
                .and_then(|part| part.strip_prefix("DEV_"))
                .filter(|part| part.len() == 12)
                .and_then(|part| u64::from_str_radix(part, 16).ok()) else { continue };
            let mut node = 0;
            if CM_Locate_DevNodeW(&mut node, id, CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                continue;
            }
            let (mut ty, mut value, mut size) = (DEVPROPTYPE::default(), 0u8, 1u32);
            if CM_Get_DevNode_PropertyW(node, &WINDOWS_BATTERY, &mut ty, Some(&mut value), &mut size, 0) == CR_SUCCESS
                && ty == DEVPROP_TYPE_BYTE && size == 1 && value <= 100
            {
                levels.push((address, value));
            }
        }
        levels
    }
}

fn read_characteristic(service: &GattDeviceService, uuid: GUID) -> Option<DataReader> {
    let result = service.GetCharacteristicsForUuidWithCacheModeAsync(uuid, BluetoothCacheMode::Cached).ok()?.join().ok()?;
    if result.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let c = result.Characteristics().ok()?.GetAt(0).ok()?;
    let value = c.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached).ok()?.join().ok()?;
    if value.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    DataReader::FromBuffer(&value.Value().ok()?).ok()
}

/// BAS 1.1, Battery Level Status: flags, estado (16 bits little-endian), campos opcionais.
fn battery_status(reader: &DataReader) -> Option<(Option<u8>, Option<bool>)> {
    let flags = reader.ReadByte().ok()?;
    let low = reader.ReadByte().ok()?;
    let _high = reader.ReadByte().ok()?;
    if low & 1 == 0 {
        return None;
    }
    let charging = match (low >> 5) & 0b11 {
        1 => Some(true),
        2 | 3 => Some(false),
        _ => None,
    };
    if flags & 1 != 0 {
        reader.ReadByte().ok()?;
        reader.ReadByte().ok()?;
    }
    let percent = if flags & 2 != 0 { reader.ReadByte().ok().filter(|&p| p <= 100) } else { None };
    Some((percent, charging))
}

fn le_battery(device: &BluetoothLEDevice, read_level: bool) -> (Option<u8>, Option<bool>) {
    let Ok(result) = device.GetGattServicesForUuidWithCacheModeAsync(BATTERY_SERVICE, BluetoothCacheMode::Cached)
        .and_then(|op| op.join()) else { return (None, None) };
    if result.Status() != Ok(GattCommunicationStatus::Success) {
        return (None, None);
    }
    let Ok(services) = result.Services() else { return (None, None) };
    let (mut percent, mut charging) = (None::<u8>, None::<bool>);
    for service in services {
        let (level, charge) = read_characteristic(&service, BATTERY_LEVEL_STATUS)
            .and_then(|r| battery_status(&r)).unwrap_or_default();
        if let Some(state) = charge {
            charging = Some(charging.unwrap_or(false) || state);
        }
        if read_level
            && let Some(level) = level.or_else(|| read_characteristic(&service, BATTERY_LEVEL)?.ReadByte().ok())
                .filter(|&p| p <= 100)
        {
            percent = Some(percent.map_or(level, |previous| previous.min(level)));
        }
        let _ = service.Close();
    }
    (percent, charging)
}

/// Contornos sobre uma grade de 16 unidades. A tinta acompanha o tema e o fundo da barra.
pub fn draw_icon(icon: Icon, size: u32, [r, g, b, a]: [u8; 4]) -> Option<Pixmap> {
    let mut pm = Pixmap::new(size, size)?;
    let mut path = PathBuilder::new();
    match icon {
        Icon::Mouse => {
            path.move_to(8.0, 1.2);
            path.cubic_to(5.1, 1.2, 4.0, 3.2, 4.0, 5.9);
            path.line_to(4.0, 10.1);
            path.cubic_to(4.0, 16.2, 12.0, 16.2, 12.0, 10.1);
            path.line_to(12.0, 5.9);
            path.cubic_to(12.0, 3.2, 10.9, 1.2, 8.0, 1.2);
            path.close();
            path.move_to(8.0, 3.7);
            path.line_to(8.0, 5.3);
            path.move_to(4.1, 7.0);
            path.line_to(11.9, 7.0);
        }
        Icon::Headphones => {
            // Dois fones acima do estojo, conforme a referência.
            for (center, stem) in [(4.8, 6.7), (11.2, 9.3)] {
                let start = if center < stem { center - 1.6 } else { center + 1.6 };
                path.move_to(stem, 7.0);
                path.line_to(stem, 3.6);
                path.cubic_to(stem, 0.5, start, 0.5, start, 3.4);
                path.quad_to(start, 5.3, center, 5.3);
                path.line_to(center, 7.0);
                path.close();
            }
            path.move_to(2.0, 8.6);
            path.line_to(14.0, 8.6);
            path.line_to(14.0, 11.8);
            path.quad_to(14.0, 14.6, 11.2, 14.6);
            path.line_to(4.8, 14.6);
            path.quad_to(2.0, 14.6, 2.0, 11.8);
            path.close();
        }
        Icon::Keyboard => {
            path.push_path(&crate::topbar::rounded_rect(0.9, 3.2, 14.2, 9.6, 1.7)?);
            for (x, y) in [(3.6, 6.2), (6.5, 6.2), (9.5, 6.2), (12.4, 6.2), (3.6, 9.7), (12.4, 9.7)] {
                path.move_to(x, y);
                path.line_to(x + 0.28, y);
            }
            path.move_to(6.0, 9.7);
            path.line_to(10.0, 9.7);
        }
        Icon::Generic => {
            path.push_path(&crate::topbar::rounded_rect(1.8, 1.8, 12.4, 12.4, 0.9)?);
            path.move_to(11.0, 6.0);
            path.line_to(11.0, 9.2);
            path.line_to(5.4, 9.2);
            path.move_to(7.4, 7.2);
            path.line_to(5.4, 9.2);
            path.line_to(7.4, 11.2);
        }
    }
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint.anti_alias = true;
    let stroke = Stroke { width: 1.35, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    let scale = size as f32 / 16.0;
    pm.stroke_path(&path.finish()?, &paint, &stroke, Transform::from_scale(scale, scale), None);
    Some(pm)
}

pub struct DevicePanel {
    device: Device,
    choosing: bool,
}

impl DevicePanel {
    pub fn new(device: Device) -> Self {
        Self { device, choosing: false }
    }
}

impl PanelContent for DevicePanel {
    fn build(&mut self) -> Vec<Widget> {
        let d = &self.device;
        let connection = match (d.classic, d.le) {
            (true, true) => "Bluetooth clássico e LE",
            (true, false) => "Bluetooth clássico",
            (false, true) => "Bluetooth LE",
            _ => "Bluetooth",
        };
        let battery = d.percent.map_or_else(|| "Não informada".into(), |p| format!("{p}%"));
        let charge = match d.charging {
            Some(true) => "Em carregamento",
            Some(false) => "Não está carregando",
            None => "Carregamento não informado",
        };
        let mut widgets = vec![
            Widget::Title(if d.name.is_empty() { tr("Dispositivo Bluetooth") } else { d.name.clone() }),
            Widget::Text(format!("{} · {}", tr("Conectado"), tr(connection))),
            Widget::Meter {
                glyph: 0xE850,
                label: "Bateria do dispositivo".into(),
                value: battery,
                detail: Some(charge.into()),
                frac: d.percent.map(|p| f32::from(p) / 100.0),
                level: 0,
            },
            Widget::Separator,
            Widget::Row { id: 1, glyph: None, text: "Trocar ícone".into(), sub: None, selected: false },
        ];
        if self.choosing {
            let selected = config::peripheral_icon(d.address);
            for (i, icon) in std::iter::once(None).chain(Icon::ALL.into_iter().map(Some)).enumerate() {
                widgets.push(Widget::Row {
                    id: 10 + i as u32,
                    glyph: None,
                    text: icon.map_or("Ícone automático", Icon::label).into(),
                    sub: None,
                    selected: selected == icon,
                });
            }
        }
        widgets
    }

    fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Click(1) => self.choosing = !self.choosing,
            Event::Click(id @ 10..=14) => {
                config::set_peripheral_icon(self.device.address, id.checked_sub(11).and_then(|i| Icon::ALL.get(i as usize)).copied());
                self.choosing = false;
                crate::topbar::peripherals_changed();
            }
            _ => return false,
        }
        true
    }

    fn notify(&mut self, msg: u32, _: usize) -> bool {
        if msg != WM_PERIPHERALS {
            return false;
        }
        if let Some(device) = devices().into_iter().find(|d| d.address == self.device.address) {
            self.device = device;
            true
        } else {
            crate::panel::close();
            false
        }
    }
}
