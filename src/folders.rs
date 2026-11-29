//! Atalhos de pastas da barra do topo e seletor nativo de diretórios.

use std::path::Path;
use std::sync::OnceLock;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_UP};
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_Downloads, FileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
    IFileOpenDialog, KF_FLAG_DEFAULT, SHGetKnownFolderPath, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::i18n::tr;
use crate::panel::{self, Event, Item, PanelContent, Widget};

const FOLDER: u16 = 0xE8B7;
const MANAGE: u32 = u32::MAX;
const VISIBLE: usize = 7;
const LIMIT: usize = 64;

fn defaults() -> &'static [(String, &'static str)] {
    static DEFAULTS: OnceLock<Vec<(String, &'static str)>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        [(FOLDERID_Documents, "Documentos"), (FOLDERID_Downloads, "Downloads")]
            .into_iter()
            .filter_map(|(id, label)| unsafe {
                let p = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
                let path = p.to_string().ok();
                CoTaskMemFree(Some(p.0.cast()));
                path.map(|p| (p, label))
            })
            .collect()
    })
}

fn valid(path: &str) -> bool {
    Path::new(path).is_absolute() && !path.contains(['\0', '"'])
}

pub fn paths() -> Vec<String> {
    crate::config::shortcut_folders()
        .map(|paths| paths.into_iter().filter(|p| valid(p)).take(LIMIT).collect())
        .unwrap_or_else(|| defaults().iter().map(|(p, _)| p.clone()).collect())
}

pub fn label(path: &str) -> String {
    if let Some((_, label)) = defaults().iter().find(|(p, _)| p == path) {
        return tr(label);
    }
    Path::new(path).file_name().and_then(|p| p.to_str()).unwrap_or(path).to_owned()
}

pub fn add(hwnd: HWND) {
    let mut paths = paths();
    if paths.len() >= LIMIT {
        return;
    }
    let selected = (|| -> windows::core::Result<String> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            let title = HSTRING::from(tr("Adicionar pasta"));
            dialog.SetTitle(&title)?;
            dialog.Show(Some(hwnd))?;
            let p = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = p.to_string();
            CoTaskMemFree(Some(p.0.cast()));
            Ok(path?)
        }
    })();
    if let Ok(path) = selected
        && valid(&path)
        && !paths.iter().any(|p| p.eq_ignore_ascii_case(&path))
    {
        paths.push(path);
        crate::config::set_shortcut_folders(&paths);
    }
}

pub fn edit(i: usize, direction: Option<isize>) {
    let mut paths = paths();
    if i >= paths.len() {
        return;
    }
    if let Some(direction) = direction {
        let Some(j) = i.checked_add_signed(direction).filter(|&j| j < paths.len()) else { return };
        paths.swap(i, j);
    } else {
        paths.remove(i);
    }
    crate::config::set_shortcut_folders(&paths);
}

pub struct FoldersPanel {
    paths: Vec<String>,
    selected: usize,
    unavailable: bool,
}

impl FoldersPanel {
    pub fn new() -> Self {
        Self { paths: paths(), selected: 0, unavailable: false }
    }

    fn open(&mut self, i: usize) -> bool {
        let Some(path) = self.paths.get(i) else { return false };
        // A ação explore é própria de pastas. Verifica o destino, que pode ter sido movido.
        let ok = Path::new(path).is_dir() && unsafe {
            ShellExecuteW(None, w!("explore"), &HSTRING::from(path), None, None, SW_SHOWNORMAL).0 as isize > 32
        };
        if ok {
            panel::close();
            false
        } else {
            self.unavailable = true;
            true
        }
    }
}

impl PanelContent for FoldersPanel {
    fn build(&mut self) -> Vec<Widget> {
        let mut widgets = vec![Widget::Title(tr("Pastas"))];
        let len = self.paths.len();
        if len == 0 {
            widgets.push(Widget::Text(tr("Adicione pastas nas Configurações.")));
        } else {
            let rows = len.min(VISIBLE);
            let start = self.selected.saturating_sub(rows - 1).min(len - rows);
            let items = self.paths.iter().enumerate().skip(start).take(rows).map(|(i, path)| Item {
                id: i as u32,
                icon: None,
                glyph: FOLDER,
                text: label(path),
                hint: String::new(),
                button: None,
            }).collect();
            widgets.push(Widget::List {
                items, rows, selected: Some(self.selected - start),
                scroll: (len > rows).then_some((start as f32 / len as f32, rows as f32 / len as f32)),
                big: false,
            });
        }
        if self.unavailable {
            widgets.push(Widget::Text(tr("Não foi possível abrir a pasta.")));
        }
        widgets.push(Widget::Row {
            id: MANAGE, glyph: Some(panel::glyph::SETTINGS), text: tr("Gerenciar pastas"), sub: None, selected: false,
        });
        widgets
    }

    fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Click(MANAGE) => {
                panel::close();
                crate::settings::open_folders();
                false
            }
            Event::Click(i) => self.open(i as usize),
            Event::Key(key) if key == VK_RETURN.0 => self.open(self.selected),
            Event::Key(key) if key == VK_DOWN.0 && self.selected + 1 < self.paths.len() => {
                self.selected += 1;
                true
            }
            Event::Key(key) if key == VK_UP.0 && self.selected > 0 => {
                self.selected -= 1;
                true
            }
            _ => false,
        }
    }
}
