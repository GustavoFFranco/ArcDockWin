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
    CM_Get_DevNode_Status, DN_STARTED, CR_BUFFER_SMALL, CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_CompatibleIds, DEVPROP_TYPE_BYTE,
    DEVPROP_TYPE_STRING, DEVPROP_TYPE_STRING_LIST, DEVPROPTYPE,
};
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
            Self::Mouse => "Mouse (Bluetooth ou USB)",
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
struct GHub {
    percent: Option<u8>,
    sampled_at: Option<String>,
    dpi: Option<u64>,
    shift: Option<u64>,
    rate: Option<u64>,
    levels: Vec<u64>,
}

impl GHub {
    fn read() -> Option<Self> {
        let data = crate::colordb::ghub_settings()?;
        let root: serde_json::Value = serde_json::from_str(&data).ok()?;
        let known = root["devices/known"]["knownList"].as_array()?;
        let mut mice = known.iter().filter(|d| d["type"] == "MOUSE");
        if mice.next()?["baseModelId"] != "pro_x_wireless_mouse" || mice.next().is_some() {
            return None;
        }
        let battery = &root["battery/proxwirelessmouse/percentage"];
        let last_profile = root["profiles/auto_switching/s_last_used_profile"].as_str();
        let settings = (|| {
            let profile_id = last_profile?;
            let profile = root["profiles"]["profiles"].as_array()?.iter().find(|p| p["id"] == profile_id)?;
            let assignment = profile["assignments"].as_array()?.iter().find(|a| a["slotId"] == "proxwirelessmouse_mouse_settings")?;
            let card_id = assignment["cardId"].as_str()?;
            let card = root["cards"]["cards"].as_array()?.iter().find(|c| c["id"] == card_id)?;
            Some(&card["mouseSettings"])
        })().unwrap_or(&serde_json::Value::Null);
        let dpi = &settings["dpiTable"];
        Some(Self {
            percent: battery["percentage"].as_u64().filter(|p| *p <= 100).map(|p| p as u8),
            sampled_at: battery["time"].as_str().map(|s| s.replace('T', " ").trim_end_matches('Z').to_owned()),
            dpi: dpi["activeDpi"].as_u64(),
            shift: dpi["shiftDpi"].as_u64(),
            rate: settings["reportRate"]["value"].as_u64(),
            levels: dpi["levels"].as_array().into_iter().flatten().filter_map(|n| n.as_u64()).collect(),
        })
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
    ghub: Option<GHub>,
}

impl Device {
    pub fn cached_battery(&self) -> bool {
        self.ghub.is_some()
    }

    pub fn is_usb(&self) -> bool {
        !self.classic && !self.le
    }
}

pub fn clear_bluetooth() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut devices) = DEVICES.lock() {
        devices.retain(Device::is_usb);
    }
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
    let show_mouse = config::module_on(config::Module::Peripheral(Icon::Mouse));
    let hwnd = hwnd.0 as isize;
    let generation = GENERATION.load(Ordering::Relaxed);
    let worker = std::thread::Builder::new().name("peripheral-battery".into()).spawn(move || {
        bluetooth::mta();
        let devices = load_connected(show_mouse);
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

fn load_connected(show_mouse: bool) -> Vec<Device> {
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
            address, category: Icon::from_glyph(glyph), name, classic: true, le: false, percent: None, charging: None, ghub: None,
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
            address, category, name: name.clone(), classic: false, le: true, percent: None, charging: None, ghub: None,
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


    if !devices.is_empty() {
        for enumerator in [w!("BTHENUM"), w!("BTHLE")] {
            visit_nodes(enumerator, |id, node| {
                if let Some(device) = bluetooth_address(id).and_then(|address| devices.get_mut(&address)) {
                    device.percent = device.percent.or_else(|| node_battery(node));
                }
            });
        }
    }
    if show_mouse {
        let mut receivers = Vec::new();
        visit_nodes(w!("USB"), |id, node| {
            if let Some(mouse) = usb_mouse(id, node) {
                if id.to_ascii_uppercase().starts_with(r"USB\VID_046D&PID_C547&MI_00\") {
                    receivers.push(mouse.address);
                }
                devices.insert(mouse.address, mouse);
            }
        });
        if let [address] = receivers.as_slice()
            && let Some(mouse) = devices.get_mut(address)
            && let Some(data) = GHub::read()
        {
            mouse.name = "Logitech G PRO X SUPERLIGHT".into();
            mouse.percent = data.percent;
            mouse.ghub = Some(data);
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

// O nó principal usa DEV_<MAC>. O serviço de áudio HFP usa o endereço no fim
// da instância, antes de _C00000000 (o GUID do serviço também contém 12 hex).
fn bluetooth_address(id: &str) -> Option<u64> {
    let mut parts = id.split('\\');
    parts.next()?;
    let hardware = parts.next()?;
    let instance = parts.next()?;
    let hex = hardware.strip_prefix("DEV_").or_else(|| {
        let (remote, suffix) = instance.rsplit('&').next()?.split_once('_')?;
        suffix.starts_with('C').then_some(remote)
    })?;
    (hex.len() == 12).then(|| u64::from_str_radix(hex, 16).ok()).flatten()
}

fn visit_nodes(enumerator: PCWSTR, mut visit: impl FnMut(&str, u32)) {
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    unsafe {
        let mut len = 0;
        if CM_Get_Device_ID_List_SizeW(&mut len, enumerator, flags) != CR_SUCCESS {
            return;
        }
        let mut ids = vec![0; len as usize];
        if CM_Get_Device_ID_ListW(enumerator, &mut ids, flags) != CR_SUCCESS {
            return;
        }
        for raw in ids.split(|&c| c == 0).take_while(|raw| !raw.is_empty()) {
            let mut node = 0;
            // A lista original termina cada ID com NUL e continua viva durante a chamada.
            if CM_Locate_DevNodeW(&mut node, PCWSTR(raw.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS {
                visit(&String::from_utf16_lossy(raw).to_ascii_uppercase(), node);
            }
        }
    }
}

fn node_battery(node: u32) -> Option<u8> {
    let (mut ty, mut value, mut size) = (DEVPROPTYPE::default(), 0u8, 1u32);
    let result = unsafe { CM_Get_DevNode_PropertyW(node, &WINDOWS_BATTERY, &mut ty, Some(&mut value), &mut size, 0) };
    (result == CR_SUCCESS && ty == DEVPROP_TYPE_BYTE && size == 1 && value <= 100).then_some(value)
}

fn string_property(node: u32, key: &DEVPROPKEY, expected: DEVPROPTYPE) -> Option<String> {
    let (mut ty, mut size) = (DEVPROPTYPE::default(), 0);
    unsafe {
        if CM_Get_DevNode_PropertyW(node, key, &mut ty, None, &mut size, 0) != CR_BUFFER_SMALL {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if CM_Get_DevNode_PropertyW(node, key, &mut ty, Some(buf.as_mut_ptr().cast()), &mut size, 0) != CR_SUCCESS
            || ty != expected {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..size as usize / 2]).trim_end_matches('\0').to_owned())
    }
}

fn usb_mouse(id: &str, node: u32) -> Option<Device> {
    let compatibles = string_property(node, &DEVPKEY_Device_CompatibleIds, DEVPROP_TYPE_STRING_LIST)?;
    if !compatibles.split('\0').any(|s| s.eq_ignore_ascii_case(r"USB\Class_03&SubClass_01&Prot_02")) {
        return None;
    }
    let (mut status, mut problem) = (Default::default(), Default::default());
    if unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) } != CR_SUCCESS
        || status.0 & DN_STARTED.0 == 0 || problem.0 != 0 {
        return None;
    }
    // Chave persistente para o ícone; o bit alto separa USB dos endereços Bluetooth de 48 bits.
    let key = id.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    let name = string_property(node, &DEVPKEY_Device_BusReportedDeviceDesc, DEVPROP_TYPE_STRING)
        .filter(|s| !s.is_empty()).unwrap_or_else(|| "Mouse USB".into());
    Some(Device {
        address: key | (1 << 63), category: Icon::Mouse, name, classic: false, le: false,
        percent: None, charging: None, ghub: None,
    })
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

fn ghub_exe() -> Option<std::path::PathBuf> {
    let path = std::path::PathBuf::from(std::env::var_os("ProgramFiles")?).join("LGHUB/lghub.exe");
    path.is_file().then_some(path)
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
            _ => "USB",
        };
        let battery = d.percent.map_or_else(|| "Não informada".into(), |p| format!("{p}%"));
        let charge = match d.charging {
            Some(true) => "Em carregamento",
            Some(false) => "Não está carregando",
            None => "Carregamento não informado",
        };
        let mut widgets = vec![
            Widget::Title(if d.name.is_empty() { tr("Dispositivo Bluetooth") } else { d.name.clone() }),
            Widget::Text(format!("{} · {}", tr(if connection == "USB" { "Interface de mouse ativa" } else { "Conectado" }), tr(connection))),
            Widget::Meter {
                glyph: 0xE850,
                label: "Bateria do dispositivo".into(),
                value: battery,
                detail: Some(match &d.ghub {
                    Some(g) => g.sampled_at.as_ref().map(|s| format!("G HUB · {s} UTC")).unwrap_or_else(|| "Última leitura do G HUB".into()),
                    None => charge.into(),
                }),
                frac: d.percent.map(|p| f32::from(p) / 100.0),
                level: 0,
            },
        ];
        if let Some(g) = &d.ghub {
            widgets.push(Widget::Text("Último perfil usado no G HUB".into()));
            if let Some(dpi) = g.dpi { widgets.push(Widget::Text(format!("Sensibilidade: {dpi} DPI"))); }
            if let Some(rate) = g.rate { widgets.push(Widget::Text(format!("Taxa de comunicação: {rate} Hz"))); }
            if !g.levels.is_empty() {
                let levels = g.levels.iter().map(u64::to_string).collect::<Vec<_>>().join(" · ");
                widgets.push(Widget::Text(format!("Níveis de DPI: {levels}")));
            }
            if let Some(shift) = g.shift { widgets.push(Widget::Text(format!("DPI Shift: {shift}"))); }
            if ghub_exe().is_some() {
                widgets.push(Widget::Row { id: 2, glyph: None, text: "Abrir Logitech G HUB".into(), sub: None, selected: false });
            }
        }
        widgets.extend([Widget::Separator,
            Widget::Row { id: 1, glyph: None, text: "Trocar ícone".into(), sub: None, selected: false },
        ]);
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
            Event::Click(2) => {
                if let Some(path) = ghub_exe() {
                    let _ = std::process::Command::new(path).spawn();
                }
            }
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
