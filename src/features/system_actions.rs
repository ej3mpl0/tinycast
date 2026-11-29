//! The system action catalog (upstream `SystemActionCatalog`) with Windows equivalents.
//! Confirmation policy lives here; `platform::system` only performs.

use crate::features::catalog::Tint;
use crate::i18n::tr;
use crate::platform::{input, registry, shell, system};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemAction {
    LockScreen,
    Sleep,
    Hibernate,
    Restart,
    ShutDown,
    SignOut,
    EmptyRecycleBin,
    OpenRecycleBin,
    ToggleAppearance,
    ToggleMute,
    VolumeUp,
    VolumeDown,
    ToggleMicrophone,
    PlayPause,
    NextTrack,
    PreviousTrack,
    ShowDesktop,
    TaskManager,
    RestartExplorer,
    Screenshot,
    TurnOffDisplay,
    ToggleHiddenFiles,
    WindowsSettings,
    Terminal,
    ControlPanel,
}

/// What an action that changes invisible state reports back through the message pill.
pub struct Feedback {
    pub message: String,
    pub changed: bool,
}

impl SystemAction {
    pub const ALL: &'static [SystemAction] = &[
        SystemAction::LockScreen,
        SystemAction::Sleep,
        SystemAction::Hibernate,
        SystemAction::Restart,
        SystemAction::ShutDown,
        SystemAction::SignOut,
        SystemAction::EmptyRecycleBin,
        SystemAction::OpenRecycleBin,
        SystemAction::ToggleAppearance,
        SystemAction::ToggleMute,
        SystemAction::VolumeUp,
        SystemAction::VolumeDown,
        SystemAction::ToggleMicrophone,
        SystemAction::PlayPause,
        SystemAction::NextTrack,
        SystemAction::PreviousTrack,
        SystemAction::ShowDesktop,
        SystemAction::TaskManager,
        SystemAction::RestartExplorer,
        SystemAction::Screenshot,
        SystemAction::TurnOffDisplay,
        SystemAction::ToggleHiddenFiles,
        SystemAction::WindowsSettings,
        SystemAction::Terminal,
        SystemAction::ControlPanel,
    ];

    pub fn id(self) -> &'static str {
        match self {
            SystemAction::LockScreen => "lock-screen",
            SystemAction::Sleep => "sleep",
            SystemAction::Hibernate => "hibernate",
            SystemAction::Restart => "restart",
            SystemAction::ShutDown => "shut-down",
            SystemAction::SignOut => "sign-out",
            SystemAction::EmptyRecycleBin => "empty-recycle-bin",
            SystemAction::OpenRecycleBin => "open-recycle-bin",
            SystemAction::ToggleAppearance => "toggle-system-appearance",
            SystemAction::ToggleMute => "toggle-mute",
            SystemAction::VolumeUp => "volume-up",
            SystemAction::VolumeDown => "volume-down",
            SystemAction::ToggleMicrophone => "toggle-microphone-mute",
            SystemAction::PlayPause => "play-pause",
            SystemAction::NextTrack => "next-track",
            SystemAction::PreviousTrack => "previous-track",
            SystemAction::ShowDesktop => "show-desktop",
            SystemAction::TaskManager => "task-manager",
            SystemAction::RestartExplorer => "restart-explorer",
            SystemAction::Screenshot => "screenshot",
            SystemAction::TurnOffDisplay => "turn-off-display",
            SystemAction::ToggleHiddenFiles => "toggle-hidden-files",
            SystemAction::WindowsSettings => "windows-settings",
            SystemAction::Terminal => "terminal",
            SystemAction::ControlPanel => "control-panel",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|a| a.id() == id)
    }

    pub fn title_en(self) -> &'static str {
        match self {
            SystemAction::LockScreen => "Lock Screen",
            SystemAction::Sleep => "Sleep",
            SystemAction::Hibernate => "Hibernate",
            SystemAction::Restart => "Restart",
            SystemAction::ShutDown => "Shut Down",
            SystemAction::SignOut => "Sign Out",
            SystemAction::EmptyRecycleBin => "Empty Recycle Bin",
            SystemAction::OpenRecycleBin => "Open Recycle Bin",
            SystemAction::ToggleAppearance => "Toggle System Appearance",
            SystemAction::ToggleMute => "Toggle Mute",
            SystemAction::VolumeUp => "Volume Up",
            SystemAction::VolumeDown => "Volume Down",
            SystemAction::ToggleMicrophone => "Toggle Microphone Mute",
            SystemAction::PlayPause => "Play/Pause Media",
            SystemAction::NextTrack => "Next Track",
            SystemAction::PreviousTrack => "Previous Track",
            SystemAction::ShowDesktop => "Show Desktop",
            SystemAction::TaskManager => "Open Task Manager",
            SystemAction::RestartExplorer => "Restart File Explorer",
            SystemAction::Screenshot => "Take Screenshot",
            SystemAction::TurnOffDisplay => "Turn Off Display",
            SystemAction::ToggleHiddenFiles => "Toggle Hidden Files",
            SystemAction::WindowsSettings => "Open Windows Settings",
            SystemAction::Terminal => "Open Terminal",
            SystemAction::ControlPanel => "Open Control Panel",
        }
    }

    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            SystemAction::LockScreen => &["lock", "bloquear"],
            SystemAction::Sleep => &["suspend", "standby", "dormir", "suspender"],
            SystemAction::Hibernate => &["hibernate", "hibernar"],
            SystemAction::Restart => &["reboot", "reiniciar"],
            SystemAction::ShutDown => &["power off", "turn off", "apagar"],
            SystemAction::SignOut => &["log out", "logout", "log off", "cerrar sesion"],
            SystemAction::EmptyRecycleBin => &["trash", "empty trash", "papelera", "vaciar"],
            SystemAction::OpenRecycleBin => &["trash", "papelera"],
            SystemAction::ToggleAppearance => &["dark mode", "light mode", "theme", "modo oscuro", "modo claro"],
            SystemAction::ToggleMute => &["mute", "sound", "silenciar", "sonido"],
            SystemAction::VolumeUp => &["louder", "subir volumen"],
            SystemAction::VolumeDown => &["quieter", "bajar volumen"],
            SystemAction::ToggleMicrophone => &["mic", "microphone", "mute mic", "microfono"],
            SystemAction::PlayPause => &["music", "media", "play", "pause", "musica"],
            SystemAction::NextTrack => &["skip", "music", "siguiente"],
            SystemAction::PreviousTrack => &["back", "music", "anterior"],
            SystemAction::ShowDesktop => &["desktop", "hide windows", "escritorio"],
            SystemAction::TaskManager => &["processes", "taskmgr", "kill", "administrador de tareas", "procesos"],
            SystemAction::RestartExplorer => &["explorer", "taskbar", "explorador"],
            SystemAction::Screenshot => &["snip", "capture", "screen", "captura", "recorte"],
            SystemAction::TurnOffDisplay => &["monitor off", "screen off", "apagar pantalla"],
            SystemAction::ToggleHiddenFiles => &["hidden", "show hidden", "ocultos"],
            SystemAction::WindowsSettings => &["settings", "configuracion", "ajustes"],
            SystemAction::Terminal => &["cmd", "powershell", "console", "consola", "wt"],
            SystemAction::ControlPanel => &["control", "panel de control"],
        }
    }

    pub fn glyph(self) -> (char, Tint) {
        match self {
            SystemAction::LockScreen => ('\u{E72E}', Tint::Gray),
            SystemAction::Sleep => ('\u{E708}', Tint::Indigo),
            SystemAction::Hibernate => ('\u{E708}', Tint::Gray),
            SystemAction::Restart => ('\u{E777}', Tint::Orange),
            SystemAction::ShutDown => ('\u{E7E8}', Tint::Red),
            SystemAction::SignOut => ('\u{E748}', Tint::Gray),
            SystemAction::EmptyRecycleBin => ('\u{E74D}', Tint::Red),
            SystemAction::OpenRecycleBin => ('\u{E74D}', Tint::Gray),
            SystemAction::ToggleAppearance => ('\u{E706}', Tint::Indigo),
            SystemAction::ToggleMute => ('\u{E74F}', Tint::Gray),
            SystemAction::VolumeUp => ('\u{E995}', Tint::Gray),
            SystemAction::VolumeDown => ('\u{E993}', Tint::Gray),
            SystemAction::ToggleMicrophone => ('\u{E720}', Tint::Red),
            SystemAction::PlayPause => ('\u{E768}', Tint::Pink),
            SystemAction::NextTrack => ('\u{E893}', Tint::Pink),
            SystemAction::PreviousTrack => ('\u{E892}', Tint::Pink),
            SystemAction::ShowDesktop => ('\u{E7F4}', Tint::Teal),
            SystemAction::TaskManager => ('\u{E9D9}', Tint::Green),
            SystemAction::RestartExplorer => ('\u{E72C}', Tint::Yellow),
            SystemAction::Screenshot => ('\u{E722}', Tint::Blue),
            SystemAction::TurnOffDisplay => ('\u{E7F4}', Tint::Gray),
            SystemAction::ToggleHiddenFiles => ('\u{E890}', Tint::Yellow),
            SystemAction::WindowsSettings => ('\u{E713}', Tint::Blue),
            SystemAction::Terminal => ('\u{E756}', Tint::Gray),
            SystemAction::ControlPanel => ('\u{E770}', Tint::Blue),
        }
    }

    /// Restart, Shut Down, Sign Out, Empty Recycle Bin and Restart Explorer confirm first.
    pub fn needs_confirmation(self) -> bool {
        matches!(
            self,
            SystemAction::Restart
                | SystemAction::ShutDown
                | SystemAction::SignOut
                | SystemAction::EmptyRecycleBin
                | SystemAction::RestartExplorer
        )
    }

    /// Whether the palette must be out of the way before the action runs (anything that sends
    /// keys or acts on "the window behind").
    pub fn needs_target_focus(self) -> bool {
        matches!(self, SystemAction::ShowDesktop)
    }

    pub fn run(self) -> Result<Option<Feedback>, String> {
        let feedback = |message: &str, changed: bool| Ok(Some(Feedback { message: message.to_string(), changed }));
        match self {
            SystemAction::LockScreen => system::lock().map(|_| None),
            SystemAction::Sleep => system::sleep().map(|_| None),
            SystemAction::Hibernate => system::hibernate().map(|_| None),
            SystemAction::Restart => system::restart().map(|_| None),
            SystemAction::ShutDown => system::shutdown().map(|_| None),
            SystemAction::SignOut => system::sign_out().map(|_| None),
            SystemAction::EmptyRecycleBin => match system::empty_recycle_bin()? {
                true => feedback(tr("Recycle Bin Emptied"), true),
                false => feedback(tr("Recycle Bin Is Already Empty"), false),
            },
            SystemAction::OpenRecycleBin => shell::open_url("shell:RecycleBinFolder").map(|_| None),
            SystemAction::ToggleAppearance => {
                let dark = registry::toggle_system_theme();
                feedback(if dark { tr("Dark Appearance") } else { tr("Light Appearance") }, true)
            }
            // Media keys: Windows shows its own volume/media flyout for these.
            SystemAction::ToggleMute => {
                input::tap(input::VK_VOLUME_MUTE);
                Ok(None)
            }
            SystemAction::VolumeUp => {
                input::tap(input::VK_VOLUME_UP);
                Ok(None)
            }
            SystemAction::VolumeDown => {
                input::tap(input::VK_VOLUME_DOWN);
                Ok(None)
            }
            SystemAction::ToggleMicrophone => {
                let muted = crate::platform::audio::toggle_microphone_mute()?;
                feedback(if muted { tr("Microphone Muted") } else { tr("Microphone Unmuted") }, true)
            }
            SystemAction::PlayPause => {
                input::tap(input::VK_MEDIA_PLAY_PAUSE);
                Ok(None)
            }
            SystemAction::NextTrack => {
                input::tap(input::VK_MEDIA_NEXT_TRACK);
                Ok(None)
            }
            SystemAction::PreviousTrack => {
                input::tap(input::VK_MEDIA_PREV_TRACK);
                Ok(None)
            }
            SystemAction::ShowDesktop => {
                input::win_chord(b'D' as u16);
                Ok(None)
            }
            SystemAction::TaskManager => shell::run_command("taskmgr.exe", "", false).map(|_| None),
            SystemAction::RestartExplorer => system::restart_explorer().map(|_| None),
            SystemAction::Screenshot => shell::open_url("ms-screenclip:").map(|_| None),
            SystemAction::TurnOffDisplay => {
                system::turn_off_display();
                Ok(None)
            }
            SystemAction::ToggleHiddenFiles => {
                let shown = registry::toggle_hidden_files();
                feedback(if shown { tr("Hidden Files Shown") } else { tr("Hidden Files Hidden") }, true)
            }
            SystemAction::WindowsSettings => shell::open_url("ms-settings:").map(|_| None),
            SystemAction::Terminal => shell::run_command("wt.exe", "", false)
                .or_else(|_| shell::run_command("powershell.exe", "", false))
                .map(|_| None),
            SystemAction::ControlPanel => shell::run_command("control.exe", "", false).map(|_| None),
        }
    }
}
